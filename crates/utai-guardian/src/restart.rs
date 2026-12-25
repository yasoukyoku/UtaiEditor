// SPDX-License-Identifier: GPL-3.0-or-later
//! Which instance of the launch plan starts next, and whether one that ended starts again (ADR-0030 item 1). This part knows
//! no process and reads no clock: the loop in `runtime.rs` says what happened, and every time is the one since the guardian
//! started.
use serde::Deserialize;
use std::time::Duration;
use utai_protocol::{
    constants::{
        NEVER_READY_STARTS, RESTART_MAX, RESTART_WINDOW_SEC, SHELL_PIN_REFUSED_EXIT,
        SHELL_RUNTIME_MISSING_EXIT,
    },
    types::Role,
};

/// What the launch plan says about an instance whose process ended or could not start.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Restart {
    /// It stays off, whatever its end was.
    #[default]
    Never,
    /// It is started again after a failed start and after every end but a clean exit, as often as the budget allows and until
    /// too many starts in a row were never ready. After an end without a code that waits until the process has gone.
    OnFailure,
}

/// How a process ended, as far as its restart is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// `done`: its end is a clean exit, so it said goodbye and nothing made its end a crash.
    Exited { code: u32, done: bool },
    /// A shell has read that something is wrong or missing, which its next start would find again (ADR-0015 item 8).
    Refused,
    /// The process could not be started.
    StartFailed,
    /// Nobody knows how it ended: its waiter failed, or the guardian gave up a process that does not end. It may still run.
    Unknown,
}

impl End {
    /// The end of a process of this role. `code`: its exit code, if it is known.
    pub fn of(role: &Role, code: Option<u32>, done: bool) -> Self {
        const REFUSALS: [u64; 2] = [SHELL_PIN_REFUSED_EXIT, SHELL_RUNTIME_MISSING_EXIT];
        match code {
            Some(code) if role.0 == Role::SHELL && REFUSALS.contains(&code.into()) => Self::Refused,
            Some(code) => Self::Exited { code, done },
            None => Self::Unknown,
        }
    }

    pub fn is_clean(self) -> bool {
        let clean = Self::Exited {
            code: 0,
            done: true,
        };
        self == clean
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// It is started again after `wait`. `attempt` counts the restarts within the window, this one included, and `remaining`
    /// those that are left after it.
    Again {
        attempt: u32,
        remaining: u32,
        wait: Duration,
    },
    /// It stays off until UtaiEditor starts again, until the user asks for one more start of a shell or of audio, or, if its
    /// end is not known, until its process has gone.
    Stay(Why),
}

/// Why an instance stays off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Its plan entry says `never`.
    Policy,
    /// It exited cleanly.
    Clean,
    /// It has refused its start.
    Refused,
    /// Its end is not known, so the old process may still run.
    Unknown,
    /// It was started again as often as the budget allows within the window.
    Spent,
    /// Its last starts all failed or ended before it was ready, however long they took.
    NeverReady,
}

impl Why {
    /// The name in the log.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Policy => "policy",
            Self::Clean => "clean",
            Self::Refused => "refused",
            Self::Unknown => "unknown",
            Self::Spent => "spent",
            Self::NeverReady => "neverReady",
        }
    }
}

/// The waits before the first, the second and the third restart within the window. A larger budget waits as long as the
/// last one.
const WAITS: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_secs(1),
    Duration::from_secs(5),
];

/// A restart counts against the budget for this long.
pub const WINDOW: Duration = Duration::from_secs(RESTART_WINDOW_SEC);

/// Whether an instance that ended is started again. `earlier`: when it was decided before to start it again. `never_ready`:
/// how many starts in a row, this one included, failed or ended before it was ready. `now`: when it ended.
/// The first answer that fits counts: the policy, a clean exit, a refusal, an unknown end, the starts that were never ready,
/// the budget.
pub fn decide(
    restart: Restart,
    end: &End,
    earlier: &[Duration],
    never_ready: u64,
    now: Duration,
) -> Decision {
    if restart == Restart::Never {
        return Decision::Stay(Why::Policy);
    }
    match end {
        End::Exited { .. } if end.is_clean() => return Decision::Stay(Why::Clean),
        End::Refused => return Decision::Stay(Why::Refused),
        End::Unknown => return Decision::Stay(Why::Unknown),
        End::Exited { .. } | End::StartFailed => {}
    }
    // Starts that are slow to fail never use up the budget, and would go on without end. Quick ones use it up with the same
    // start, and the user has to read that it never ran, not that it kept ending.
    if never_ready >= NEVER_READY_STARTS {
        return Decision::Stay(Why::NeverReady);
    }
    // As in the budget of the Tauri shell: a restart counts while less than the window has passed since.
    let within = earlier
        .iter()
        .filter(|at| now.saturating_sub(**at) < WINDOW)
        .count();
    let budget = RESTART_MAX as usize;
    if within >= budget {
        return Decision::Stay(Why::Spent);
    }
    Decision::Again {
        attempt: within as u32 + 1,
        remaining: (budget - within - 1) as u32,
        wait: WAITS[within.min(WAITS.len() - 1)],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// Its first turn has not come yet.
    Queued,
    /// Its process is being created, or runs.
    Running,
    /// It ended and starts again at this time.
    Waiting { due: Duration },
    /// It has ended or could not start, or nobody has asked for it yet, and stays off.
    Stopped(Off),
}

/// An instance that stays off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Off {
    /// Missing if it has not been started at all.
    pub why: Option<Why>,
    /// Nothing of its last process is left that a new one would meet.
    pub can_start: bool,
}

/// The state of every instance, by its place in the plan.
pub struct Instances {
    slots: Vec<Slot>,
    /// How many of them the plan has. It is over without the others.
    planned: usize,
    /// Something is on the screen that waits for an answer of the user, so it is not over.
    pub held: bool,
    /// When it was decided to start each one again.
    restarts: Vec<Vec<Duration>>,
    /// How many of its last starts in a row failed or ended before it was ready.
    never_ready: Vec<u64>,
    /// The instance that started first last, while the next first start waits for it, and until when it does. That has no
    /// limit while the process is being created.
    awaited: Option<(usize, Duration)>,
    /// How long a restart is kept: [`WINDOW`], which a test can replace.
    pub window: Duration,
}

impl Instances {
    pub fn new(count: usize) -> Self {
        Self {
            slots: vec![Slot::Queued; count],
            planned: count,
            held: false,
            restarts: vec![Vec::new(); count],
            never_ready: vec![0; count],
            awaited: None,
            window: WINDOW,
        }
    }

    /// Adds an instance that no plan has, and gives its place. It starts only when [`Self::start_again`] asks for it.
    pub fn add(&mut self) -> usize {
        self.slots.push(Slot::Stopped(Off {
            why: None,
            can_start: true,
        }));
        self.restarts.push(Vec::new());
        self.never_ready.push(0);
        self.slots.len() - 1
    }

    /// Whether this instance stays off, and why.
    pub fn off(&self, place: usize) -> Option<Off> {
        match self.slots[place] {
            Slot::Stopped(off) => Some(off),
            _ => None,
        }
    }

    /// How many of its last starts in a row failed or ended before it was ready.
    pub fn never_ready(&self, place: usize) -> u64 {
        self.never_ready[place]
    }

    /// Makes one more start of an instance that stays off due now, and says whether that is so. It is not where there could
    /// be two of it: while a start is on its way or a process runs, and after an end that is not known. `forget`: what
    /// happened before counts no more, neither its restarts nor its starts that were never ready.
    pub fn start_again(&mut self, place: usize, forget: bool, now: Duration) -> bool {
        if !self.off(place).is_some_and(|off| off.can_start) {
            return false;
        }
        if forget {
            self.restarts[place].clear();
            self.never_ready[place] = 0;
        }
        self.slots[place] = Slot::Waiting { due: now };
        true
    }

    /// The instance to start now: one whose wait for its restart is over, else the next one in the order of the plan. That
    /// starts when the one before is ready, has exited or has used up its time. A restart waits for nobody, and nobody waits
    /// for it.
    pub fn due(&self, now: Duration) -> Option<usize> {
        let again = self
            .slots
            .iter()
            .position(|slot| matches!(slot, Slot::Waiting { due } if *due <= now));
        again.or_else(|| match self.awaited {
            Some(_) => None,
            None => self.slots.iter().position(|slot| *slot == Slot::Queued),
        })
    }

    /// The instance that was not ready in time. Each one is named once, and the next start no longer waits for it.
    pub fn overdue(&mut self, now: Duration) -> Option<usize> {
        self.awaited
            .take_if(|(_, until)| now >= *until)
            .map(|(place, _)| place)
    }

    /// The process of this instance is being created, however long that takes. The instance is not due again before this start
    /// has ended, so there are never two of it. After its first start the next one waits for it.
    pub fn creating(&mut self, place: usize) {
        if self.slots[place] == Slot::Queued {
            self.awaited = Some((place, Duration::MAX));
        }
        self.slots[place] = Slot::Running;
    }

    /// The process that was created runs. If the next start waits for it, then until this time at most.
    pub fn started(&mut self, place: usize, until: Duration) {
        if self.awaited.is_some_and(|(awaited, _)| awaited == place) {
            self.awaited = Some((place, until));
        }
    }

    /// The instance is ready, or its process has exited.
    pub fn released(&mut self, place: usize) {
        self.awaited.take_if(|(awaited, _)| *awaited == place);
    }

    /// Nothing more comes of this start, or the instance could not start at all. `ready`: whether it was ready before that.
    /// This decides whether it starts again. After an end that is not known it is asked once more when the process has gone.
    pub fn ended(
        &mut self,
        place: usize,
        restart: Restart,
        end: &End,
        ready: bool,
        now: Duration,
    ) -> Decision {
        self.released(place);
        // The start of a process that goes only now was counted when nobody knew its end.
        if self.off(place).is_none_or(|off| off.can_start) {
            self.never_ready[place] = match ready {
                true => 0,
                false => self.never_ready[place] + 1,
            };
        }
        let never_ready = self.never_ready[place];
        // Only the restarts within the window count, so only those are kept: never more than the budget.
        self.restarts[place].retain(|at| now.saturating_sub(*at) < self.window);
        let decision = decide(restart, end, &self.restarts[place], never_ready, now);
        self.slots[place] = match decision {
            Decision::Again { wait, .. } => {
                self.restarts[place].push(now);
                Slot::Waiting { due: now + wait }
            }
            Decision::Stay(why) => Slot::Stopped(Off {
                why: Some(why),
                can_start: *end != End::Unknown,
            }),
        };
        decision
    }

    /// The next start of this instance is not due before this time, if one is to come at all.
    pub fn postpone(&mut self, place: usize, until: Duration) {
        if let Slot::Waiting { due } = &mut self.slots[place] {
            *due = (*due).max(until);
        }
    }

    /// How long the loop may wait for something to happen, at most until its next look at `look`: until a start is due, or
    /// not at all if one is due now. `None` when it is over, and the loop must not wait at all.
    pub fn wait(&self, now: Duration, look: Duration) -> Option<Duration> {
        if self.over() {
            return None;
        }
        if self.due(now).is_some() {
            return Some(Duration::ZERO);
        }
        let waiting = self.slots.iter().filter_map(|slot| match slot {
            Slot::Waiting { due } => Some(*due),
            _ => None,
        });
        let awaited = self.awaited.map(|(_, until)| until);
        let until = waiting.chain(awaited).fold(look, Duration::min);
        Some(until.saturating_sub(now))
    }

    /// Nothing of the plan runs, nothing of it is to start any more, and the user is asked nothing.
    pub fn over(&self) -> bool {
        let mut planned = self.slots[..self.planned].iter();
        !self.held && planned.all(|slot| matches!(slot, Slot::Stopped(_)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    /// When the loop looks next in these tests: later than every time that they use.
    const LOOK: Duration = at(100);

    const FAILED: End = End::Exited {
        code: 1,
        done: false,
    };

    fn again(attempt: u32, remaining: u32, wait: u64) -> Decision {
        Decision::Again {
            attempt,
            remaining,
            wait: at(wait),
        }
    }

    /// Its process is created at once.
    fn begin(instances: &mut Instances, place: usize, until: Duration) {
        instances.creating(place);
        instances.started(place, until);
    }

    /// Three instances, of which the first one has started and gets 30 s.
    fn first_started() -> Instances {
        let mut instances = Instances::new(3);
        assert_eq!(instances.wait(at(1), LOOK), Some(Duration::ZERO));
        assert_eq!(instances.due(at(1)), Some(0));
        begin(&mut instances, 0, at(30));
        assert_eq!(instances.due(at(1)), None);
        assert_eq!(instances.wait(at(1), LOOK), Some(at(29)));
        assert_eq!(instances.wait(at(1), at(2)), Some(at(1)));
        instances
    }

    /// Its end under `never`.
    fn stop(instances: &mut Instances, place: usize) {
        let decision = instances.ended(place, Restart::Never, &FAILED, false, at(0));
        assert_eq!(decision, Decision::Stay(Why::Policy));
    }

    /// What becomes of one instance whose starts last this many seconds each and then fail. `ready` says of each start, from 1
    /// on, whether it is ready before that. How many starts there were, when the last one ended and why the instance stays
    /// off, or `None` if it goes on after a hundred.
    fn starts_of(seconds: u64, ready: fn(u64) -> bool) -> Option<(u64, Duration, Why)> {
        let mut instances = Instances::new(1);
        let mut now = at(0);
        for start in 1..=100 {
            assert_eq!(instances.due(now), Some(0), "{start}");
            begin(&mut instances, 0, now + at(30));
            now += at(seconds);
            match instances.ended(0, Restart::OnFailure, &FAILED, ready(start), now) {
                Decision::Again { wait, .. } => now += wait,
                Decision::Stay(why) => return Some((start, now, why)),
            }
        }
        None
    }

    #[test]
    fn a_restart_is_decided_by_the_policy_a_clean_exit_an_unknown_end_and_the_budget() {
        let ms = Duration::from_millis;
        let exited = |code, done| End::Exited { code, done };
        let failed = |code| exited(code, false);
        let (never, on) = (Restart::Never, Restart::OnFailure);
        let stay = Decision::Stay;
        let none: &[Duration] = &[];
        let (one, two, three): (&[_], &[_], &[_]) =
            (&[at(0)], &[at(0), at(10)], &[at(0), at(10), at(20)]);
        // In this order.
        let rows = [
            (never, failed(0xC000_0005), none, at(0), stay(Why::Policy)),
            (never, End::StartFailed, none, at(0), stay(Why::Policy)),
            (never, End::Unknown, none, at(0), stay(Why::Policy)),
            (on, failed(0xC000_0005), none, at(0), again(1, 2, 0)),
            // Every failure counts.
            (on, failed(101), none, at(0), again(1, 2, 0)),
            (on, failed(1), none, at(0), again(1, 2, 0)),
            (on, failed(0x2055_0010), none, at(0), again(1, 2, 0)),
            (on, failed(0xC000_0135), none, at(0), again(1, 2, 0)),
            (on, End::StartFailed, none, at(0), again(1, 2, 0)),
            // A silent exit is a failure.
            (on, failed(0), none, at(0), again(1, 2, 0)),
            // A clean exit comes before the budget.
            (on, exited(0, true), none, at(0), stay(Why::Clean)),
            (on, exited(0, true), three, at(30), stay(Why::Clean)),
            // A goodbye alone is no clean exit.
            (on, exited(0xC000_0005, true), none, at(0), again(1, 2, 0)),
            // The old process may still run.
            (on, End::Unknown, none, at(0), stay(Why::Unknown)),
            (on, End::Unknown, three, at(30), stay(Why::Unknown)),
            (on, FAILED, one, at(10), again(2, 1, 1)),
            (on, FAILED, two, at(20), again(3, 0, 5)),
            (on, FAILED, three, at(30), stay(Why::Spent)),
            (on, FAILED, three, ms(299_999), stay(Why::Spent)),
            // The edge, as in the budget of the Tauri shell.
            (on, FAILED, three, at(300), again(3, 0, 5)),
            // Time is the only reset.
            (on, FAILED, three, at(3600), again(1, 2, 0)),
        ];
        for (restart, end, earlier, now, decision) in rows {
            let decided = decide(restart, &end, earlier, 0, now);
            assert_eq!(decided, decision, "{restart:?} {end:?} {earlier:?} {now:?}");
        }
    }

    #[test]
    fn four_starts_in_a_row_that_were_never_ready_are_the_reason_also_when_the_budget_is_spent() {
        let (never, on) = (Restart::Never, Restart::OnFailure);
        let clean = End::Exited {
            code: 0,
            done: true,
        };
        let one: &[Duration] = &[at(0)];
        let three: &[Duration] = &[at(0), at(10), at(20)];
        let rows = [
            (never, FAILED, one, 4, Decision::Stay(Why::Policy)),
            (on, clean, one, 4, Decision::Stay(Why::Clean)),
            (on, End::Unknown, one, 4, Decision::Stay(Why::Unknown)),
            (on, FAILED, three, 4, Decision::Stay(Why::NeverReady)),
            (on, FAILED, three, 3, Decision::Stay(Why::Spent)),
            (on, FAILED, one, 4, Decision::Stay(Why::NeverReady)),
            // A start that failed was not ready either.
            (
                on,
                End::StartFailed,
                one,
                4,
                Decision::Stay(Why::NeverReady),
            ),
            (on, FAILED, &[], 4, Decision::Stay(Why::NeverReady)),
            (on, FAILED, one, 3, again(2, 1, 1)),
        ];
        for (restart, end, earlier, never_ready, decision) in rows {
            let decided = decide(restart, &end, earlier, never_ready, at(30));
            assert_eq!(decided, decision, "{end:?} {earlier:?} {never_ready}");
        }
    }

    #[test]
    fn a_shell_that_refuses_its_start_is_not_started_again_and_nothing_else_can_refuse() {
        let shell = Role(Role::SHELL.into());
        let audio = Role(Role::AUDIO.into());
        let decided = |role, code, done, restart| {
            let end = End::of(role, Some(code), done);
            decide(restart, &end, &[], 1, at(0))
        };
        let on = Restart::OnFailure;
        for code in [0x2055_0001, 0x2055_0002] {
            // Whether it said goodbye before does not matter.
            for done in [false, true] {
                let stays = decided(&shell, code, done, on);
                assert_eq!(stays, Decision::Stay(Why::Refused), "{code:#x}");
            }
            assert_eq!(decided(&audio, code, false, on), again(1, 2, 0));
            // Under this policy nothing starts again, and the user hears of a refusal all the same.
            let never = decided(&shell, code, false, Restart::Never);
            assert_eq!(never, Decision::Stay(Why::Policy));
            assert_eq!(End::of(&shell, Some(code), false), End::Refused);
        }
        // What the shell could not read is no refusal, nor is any other failure.
        for code in [1, 0x2055_0003, 0x2055_0010, 0xC000_0005] {
            assert_eq!(decided(&shell, code, false, on), again(1, 2, 0));
        }
        assert_eq!(End::of(&shell, None, false), End::Unknown);
        assert!(End::of(&shell, Some(0), true).is_clean());
    }

    #[test]
    fn one_more_start_is_given_only_where_there_cannot_be_two() {
        let on = Restart::OnFailure;
        let clean = End::Exited {
            code: 0,
            done: true,
        };
        // Why it stays off, and whether it can start.
        for (restart, end, can_start) in [
            (Restart::Never, FAILED, true),
            (on, End::Refused, true),
            (on, clean, true),
            // Its last process may still run: its waiter failed, or it was given up. The policy does not change that.
            (on, End::Unknown, false),
            (Restart::Never, End::Unknown, false),
        ] {
            let mut instances = Instances::new(1);
            begin(&mut instances, 0, at(30));
            instances.ended(0, restart, &end, true, at(1));
            assert_eq!(instances.off(0).unwrap().can_start, can_start, "{end:?}");
            assert_eq!(instances.start_again(0, true, at(9)), can_start);
            let due = can_start.then_some(0);
            assert_eq!(instances.due(at(9)), due, "{restart:?} {end:?}");
            assert_eq!(instances.over(), !can_start);
        }
        // Before its first turn, while its process is created or runs, and while its restart waits.
        let mut instances = Instances::new(1);
        assert!(!instances.start_again(0, true, at(0)));
        instances.creating(0);
        assert!(!instances.start_again(0, true, at(0)));
        instances.started(0, at(30));
        assert!(!instances.start_again(0, true, at(0)));
        for _ in 0..2 {
            instances.ended(0, on, &FAILED, true, at(1));
        }
        assert!(!instances.start_again(0, true, at(1)));
        assert_eq!(instances.due(at(1)), None);
        assert_eq!(instances.due(at(2)), Some(0));
    }

    #[test]
    fn an_instance_whose_process_goes_late_starts_again_within_the_same_counts() {
        let on = Restart::OnFailure;
        // Its end is not known at first, and then the process has gone after all.
        let goes_late = |instances: &mut Instances, restart, ready, end: &End, now| {
            begin(instances, 0, at(now + 30));
            let decision = instances.ended(0, restart, &End::Unknown, ready, at(now));
            assert!(matches!(decision, Decision::Stay(_)), "{decision:?}");
            assert_eq!(instances.due(at(now + 9)), None);
            instances.ended(0, restart, end, ready, at(now + 9))
        };
        // The budget: an end that comes late is one end.
        let mut instances = Instances::new(1);
        let decisions =
            [0, 10, 20, 30].map(|now| goes_late(&mut instances, on, true, &FAILED, now));
        let spent = Decision::Stay(Why::Spent);
        let expected = [again(1, 2, 0), again(2, 1, 1), again(3, 0, 5), spent];
        assert_eq!(decisions, expected);
        assert!(instances.off(0).unwrap().can_start);
        // The starts that were never ready: each one counts once.
        let mut instances = Instances::new(1);
        let decisions =
            [0, 1000, 2000, 3000].map(|now| goes_late(&mut instances, on, false, &FAILED, now));
        let off = Decision::Stay(Why::NeverReady);
        assert_eq!(
            decisions,
            [again(1, 2, 0), again(1, 2, 0), again(1, 2, 0), off]
        );
        // What keeps every other one off keeps this one off too.
        let mut instances = Instances::new(1);
        for (restart, end, why) in [
            (Restart::Never, FAILED, Why::Policy),
            (on, End::Refused, Why::Refused),
        ] {
            let decision = goes_late(&mut instances, restart, true, &end, 0);
            assert_eq!(decision, Decision::Stay(why));
            assert!(instances.off(0).unwrap().can_start);
        }
    }

    #[test]
    fn one_more_start_forgets_what_was_before_only_when_it_is_told_to() {
        for forget in [true, false] {
            // Its restarts are used up.
            let mut instances = Instances::new(1);
            let on = Restart::OnFailure;
            let fails = |instances: &mut Instances, ready, now| {
                begin(instances, 0, at(30));
                instances.ended(0, on, &FAILED, ready, at(now))
            };
            for _ in 0..3 {
                fails(&mut instances, true, 0);
            }
            assert_eq!(
                fails(&mut instances, true, 0),
                Decision::Stay(Why::Spent),
                "{forget}"
            );
            assert!(instances.start_again(0, forget, at(1)));
            let expected = match forget {
                true => again(1, 2, 0),
                false => Decision::Stay(Why::Spent),
            };
            assert_eq!(fails(&mut instances, true, 1), expected);
            // None of its starts was ready, however long they took.
            let mut instances = Instances::new(1);
            for start in 0..3 {
                fails(&mut instances, false, 1000 * start);
            }
            let last = fails(&mut instances, false, 3000);
            assert_eq!(last, Decision::Stay(Why::NeverReady));
            assert!(instances.start_again(0, forget, at(4000)));
            let expected = match forget {
                true => again(1, 2, 0),
                false => Decision::Stay(Why::NeverReady),
            };
            assert_eq!(fails(&mut instances, false, 4000), expected);
        }
    }

    #[test]
    fn an_instance_that_no_plan_has_starts_only_when_asked_and_does_not_keep_the_program() {
        let mut instances = Instances::new(1);
        assert_eq!(instances.add(), 1);
        // Nobody waits for it, and it waits for nobody.
        assert_eq!(instances.due(at(0)), Some(0));
        instances.creating(0);
        assert_eq!(instances.due(at(0)), None);
        assert!(instances.start_again(1, false, at(0)));
        assert_eq!(instances.due(at(0)), Some(1));
        begin(&mut instances, 1, at(30));
        assert_eq!(instances.overdue(at(1000)), None);
        // The program is over although it runs, unless something on the screen waits for the user.
        stop(&mut instances, 0);
        assert!(instances.over());
        instances.held = true;
        assert!(!instances.over());
        assert_eq!(instances.wait(at(1), LOOK), Some(at(99)));
        // It starts again by the same rules.
        let decision = instances.ended(1, Restart::OnFailure, &FAILED, true, at(1));
        assert_eq!(decision, again(1, 2, 0));
        assert_eq!(instances.due(at(1)), Some(1));
        instances.held = false;
        assert_eq!(instances.wait(at(1), LOOK), None);
    }

    #[test]
    fn starts_that_are_never_ready_end_after_the_fourth_however_long_they_take() {
        // Four starts, and waits of 0 s, 1 s and at most 5 s between them.
        let quick = [(0, 6), (1, 10), (90, 366)];
        let too_slow_to_use_up_the_budget = [(98, 398), (101, 410), (280, 1122)];
        for (seconds, over) in quick.into_iter().chain(too_slow_to_use_up_the_budget) {
            let became = starts_of(seconds, |_| false);
            let off = Some((4, at(over), Why::NeverReady));
            assert_eq!(became, off, "{seconds} s");
        }
        // One that was ready before each end has used up its budget.
        assert_eq!(starts_of(0, |_| true), Some((4, at(6), Why::Spent)));
    }

    #[test]
    fn only_readiness_sets_the_count_of_starts_that_were_never_ready_back() {
        // The first start is ready, and then every fourth one or every fifth one.
        assert_eq!(starts_of(101, |start| start % 4 == 1), None);
        let fifth = starts_of(101, |start| start % 5 == 1);
        assert_eq!(fifth, Some((5, at(516), Why::NeverReady)));
        // Ready each time: it goes on as before.
        assert_eq!(starts_of(101, |_| true), None);
        // The count of one instance says nothing about another one.
        let mut instances = Instances::new(2);
        let mut decisions = Vec::new();
        for cycle in 1..=4 {
            for place in [0, 1] {
                let now = at(1000 * cycle);
                let on = Restart::OnFailure;
                decisions.push(instances.ended(place, on, &FAILED, place == 1, now));
            }
        }
        let first = again(1, 2, 0);
        let off = Decision::Stay(Why::NeverReady);
        let expected = [first, first, first, first, first, first, off, first];
        assert_eq!(decisions, expected);
    }

    #[test]
    fn each_restart_counts_and_the_waits_grow_until_the_budget_is_spent() {
        let mut instances = Instances::new(1);
        let mut decisions = Vec::new();
        for now in [0, 0, 1, 6] {
            let place = instances.due(at(now)).expect("nothing is due");
            begin(&mut instances, place, at(now + 30));
            decisions.push(instances.ended(place, Restart::OnFailure, &FAILED, true, at(now)));
            if let Some(Decision::Again { wait, .. }) = decisions.last() {
                let due = at(now) + *wait;
                if !wait.is_zero() {
                    assert_eq!(instances.due(due - Duration::from_millis(1)), None);
                    assert_eq!(instances.wait(at(now), LOOK), Some(*wait));
                }
                assert_eq!(instances.due(due), Some(0));
            }
        }
        let expected = [
            again(1, 2, 0),
            again(2, 1, 1),
            again(3, 0, 5),
            Decision::Stay(Why::Spent),
        ];
        assert_eq!(decisions, expected);
        assert_eq!(instances.due(at(1000)), None);
        assert!(instances.over());
        assert_eq!(instances.wait(at(6), LOOK), None);
    }

    #[test]
    fn only_the_restarts_within_the_window_are_kept() {
        let mut instances = Instances::new(1);
        // Failures 101 s apart: each one finds fewer restarts within the window than the budget allows.
        for cycle in 0..10 {
            let now = at(101 * cycle);
            begin(&mut instances, 0, now + at(30));
            let decision = instances.ended(0, Restart::OnFailure, &FAILED, true, now);
            assert!(
                matches!(decision, Decision::Again { .. }),
                "{cycle} {decision:?}"
            );
            let kept = &instances.restarts[0];
            assert!(kept.len() <= RESTART_MAX as usize, "{cycle} {kept:?}");
        }
        assert_eq!(instances.restarts[0], [at(707), at(808), at(909)]);
    }

    #[test]
    fn two_that_end_together_have_a_budget_each() {
        for first in [0, 1] {
            let mut instances = Instances::new(2);
            for place in [0, 1] {
                assert_eq!(instances.due(at(0)), Some(place));
                begin(&mut instances, place, at(30));
                instances.released(place);
            }
            // The first one has used up two restarts already.
            for _ in 0..2 {
                let decision = instances.ended(0, Restart::OnFailure, &FAILED, true, at(0));
                assert!(matches!(decision, Decision::Again { .. }), "{decision:?}");
                begin(&mut instances, 0, at(30));
            }
            let mut decisions = [None, None];
            for place in [first, 1 - first] {
                let decision = instances.ended(place, Restart::OnFailure, &FAILED, true, at(9));
                decisions[place] = Some(decision);
            }
            let expected = [Some(again(3, 0, 5)), Some(again(1, 2, 0))];
            assert_eq!(decisions, expected, "{first}");
        }
    }

    #[test]
    fn the_next_one_starts_when_the_one_before_is_ready_has_exited_or_took_too_long() {
        // Ready or exited.
        let mut instances = first_started();
        assert_eq!(instances.overdue(at(29)), None);
        instances.released(0);
        assert_eq!(instances.wait(at(29), LOOK), Some(Duration::ZERO));
        assert_eq!(instances.due(at(29)), Some(1));
        assert_eq!(instances.overdue(at(31)), None);

        // Too late, which is said once.
        let mut instances = first_started();
        assert_eq!(instances.overdue(at(30)), Some(0));
        assert_eq!(instances.overdue(at(30)), None);
        assert_eq!(instances.due(at(30)), Some(1));

        // Ended, or not started at all.
        let mut instances = first_started();
        stop(&mut instances, 0);
        assert_eq!(instances.due(at(1)), Some(1));
        stop(&mut instances, 1);
        assert_eq!(instances.due(at(1)), Some(2));
    }

    #[test]
    fn a_process_that_is_being_created_is_awaited_without_a_limit_and_never_created_twice() {
        let late = at(1_000_000);
        let mut instances = Instances::new(3);
        instances.creating(0);
        assert_eq!(instances.due(late), None);
        assert_eq!(instances.overdue(late), None);
        assert_eq!(instances.wait(late, late + at(1)), Some(at(1)));
        assert!(!instances.over());
        // Its time begins when it runs.
        instances.started(0, late + at(30));
        assert_eq!(instances.overdue(late + at(29)), None);
        assert_eq!(instances.overdue(late + at(30)), Some(0));
        assert_eq!(instances.due(late), Some(1));
        instances.creating(1);
        // A restart goes ahead meanwhile, and does not come twice either. It does not end the wait for the other one.
        let decision = instances.ended(0, Restart::OnFailure, &FAILED, true, late);
        assert_eq!(decision, again(1, 2, 0));
        assert_eq!(instances.due(late), Some(0));
        instances.creating(0);
        assert_eq!(instances.due(late), None);
        instances.started(0, late);
        assert_eq!(instances.overdue(late), None);
        assert_eq!(instances.due(late), None);
        // The creation failed.
        stop(&mut instances, 1);
        assert_eq!(instances.due(late), Some(2));
    }

    #[test]
    fn a_restart_holds_up_nobody_and_waits_for_nobody() {
        let mut instances = first_started();
        instances.released(0);
        begin(&mut instances, 1, at(60));
        // The first one fails while the second one is awaited, and starts again at once.
        let decision = instances.ended(0, Restart::OnFailure, &FAILED, true, at(5));
        assert_eq!(decision, again(1, 2, 0));
        assert_eq!(instances.due(at(5)), Some(0));
        begin(&mut instances, 0, at(35));
        // The second one is still awaited, and nothing else.
        assert_eq!(instances.due(at(5)), None);
        assert_eq!(instances.wait(at(5), LOOK), Some(at(55)));
        assert_eq!(instances.overdue(at(35)), None);
        assert_eq!(instances.overdue(at(60)), Some(1));
        assert_eq!(instances.due(at(60)), Some(2));
    }

    #[test]
    fn a_restart_can_be_held_back_but_not_brought_forward() {
        let mut instances = first_started();
        // Nothing waits there.
        instances.postpone(0, at(50));
        instances.postpone(1, at(50));
        assert_eq!(instances.wait(at(1), LOOK), Some(at(29)));
        instances.ended(0, Restart::OnFailure, &FAILED, true, at(2));
        instances.postpone(0, at(4));
        // The next first start goes ahead.
        assert_eq!(instances.due(at(3)), Some(1));
        begin(&mut instances, 1, at(30));
        assert_eq!(instances.due(at(3)), None);
        assert_eq!(instances.wait(at(3), LOOK), Some(at(1)));
        assert_eq!(instances.due(at(4)), Some(0));
        begin(&mut instances, 0, at(40));
        // The second restart waits for a second in any case.
        instances.ended(0, Restart::OnFailure, &FAILED, true, at(10));
        instances.postpone(0, at(10));
        instances.released(1);
        assert_eq!(instances.due(at(10)), Some(2));
        begin(&mut instances, 2, at(40));
        assert_eq!(instances.due(at(10)), None);
        assert_eq!(instances.due(at(11)), Some(0));
    }

    #[test]
    fn what_happens_to_an_earlier_one_does_not_release_the_next_start() {
        let mut instances = first_started();
        assert_eq!(instances.overdue(at(30)), Some(0));
        begin(&mut instances, 1, at(60));
        // It is ready after all, and ends.
        instances.released(0);
        stop(&mut instances, 0);
        assert_eq!(instances.due(at(40)), None);
        assert_eq!(instances.wait(at(40), LOOK), Some(at(20)));
        instances.released(1);
        assert_eq!(instances.due(at(40)), Some(2));
    }

    #[test]
    fn it_is_over_when_every_one_has_ended_and_none_is_left_to_start() {
        assert!(Instances::new(0).over());
        assert_eq!(Instances::new(0).wait(at(0), LOOK), None);
        let mut instances = first_started();
        stop(&mut instances, 0);
        assert!(!instances.over());
        begin(&mut instances, 1, at(30));
        instances.released(1);
        begin(&mut instances, 2, at(30));
        stop(&mut instances, 2);
        // The second one still runs, and nothing is to do before something happens but the next look.
        assert!(!instances.over());
        assert_eq!(instances.due(at(5)), None);
        assert_eq!(instances.wait(at(5), LOOK), Some(at(95)));
        // Its end is the last thing: the loop does not wait for its next look.
        stop(&mut instances, 1);
        assert!(instances.over());
        assert_eq!(instances.wait(at(5), LOOK), None);
        // The only start fails.
        let mut instances = Instances::new(1);
        stop(&mut instances, 0);
        assert_eq!(instances.wait(at(0), LOOK), None);
        // One that waits for its restart is not over.
        let mut instances = Instances::new(1);
        instances.ended(0, Restart::OnFailure, &End::StartFailed, false, at(0));
        begin(&mut instances, 0, at(30));
        instances.ended(0, Restart::OnFailure, &End::StartFailed, false, at(0));
        assert!(!instances.over());
        assert_eq!(instances.wait(at(0), LOOK), Some(at(1)));
    }
}
