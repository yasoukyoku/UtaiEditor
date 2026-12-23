// SPDX-License-Identifier: GPL-3.0-or-later
//! Tells a process that hangs from one that is only slow, by its heartbeats. This part reads no clock and asks no process:
//! the caller looks at regular times and passes on what it sees.
use std::time::Duration;
use utai_protocol::constants::READINESS_TIMEOUT_MS;

/// A caller that comes back later than this did not run itself: the machine slept, somebody stopped it, or it was busy.
pub const LATE: Duration = Duration::from_secs(1);
/// The longest announcement that counts.
const LONGEST_BUSY: Duration = Duration::from_millis(READINESS_TIMEOUT_MS);
/// With less processor time than this in its whole silence, a process waits for something.
const IDLE: Duration = Duration::from_millis(50);
/// A process that is silent but works is judged after this many limits.
const PATIENCE: u32 = 3;

/// One or more heartbeats since the last look; `busy` is that of the newest.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Beat {
    pub busy: Option<Duration>,
}
/// Why a process cannot run, so that its silence says nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    Debugger,
    Suspended,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Fine,
    Unwatched(Stopped),
    /// `cpu` is the processor time of the silence, if it is known.
    Hung {
        silent: Duration,
        cpu: Option<Duration>,
    },
    Recovered {
        silent: Duration,
    },
}
#[derive(Debug)]
pub struct Watch {
    limit: Duration,
    /// The limit alone decides, whatever the process computed. It holds until `connected`.
    limit_alone: bool,
    silence: Duration,
    /// The processor time of the process at the begin of the silence, once a look has read it.
    base: Option<Option<Duration>>,
    /// What is left of an announcement.
    busy: Duration,
    /// The silence that was reported as a hang, and how much longer it is by now.
    hang: Option<Duration>,
    judged: bool,
    unwatched: bool,
    longest: Duration,
}
impl Watch {
    /// `limit` is that of the start. It holds until `connected`.
    pub fn new(limit: Duration) -> Self {
        Self {
            limit,
            limit_alone: false,
            silence: Duration::ZERO,
            base: None,
            busy: Duration::ZERO,
            hang: None,
            judged: false,
            unwatched: false,
            longest: Duration::ZERO,
        }
    }
    /// As `new`, for a process whose start has a fixed time. Its processor time says nothing about such a start: a slow one
    /// may use none while the disk reads a library, and one that never gets any further may use a little.
    pub fn with_fixed_start(limit: Duration) -> Self {
        Self {
            limit_alone: true,
            ..Self::new(limit)
        }
    }
    /// The process is ready, and from now on it has to beat. What its start took is no silence. Like a beat, its readiness
    /// ends a hang that was reported before it: then the verdict is `Recovered`.
    pub fn connected(&mut self, limit: Duration) -> Verdict {
        self.limit = limit;
        self.limit_alone = false;
        self.longest = Duration::ZERO;
        self.judged = false;
        self.unwatched = false;
        self.begin(None);
        match self.hang.take() {
            Some(silent) => Verdict::Recovered { silent },
            None => Verdict::Fine,
        }
    }
    /// Gives a process that was judged another whole limit, after which it is judged again.
    pub fn restart_silence(&mut self) {
        self.judged = false;
        self.begin(None);
    }
    /// The silence and its processor time always begin together. `None` leaves this to the next look.
    fn begin(&mut self, cpu: Option<Option<Duration>>) {
        self.silence = Duration::ZERO;
        self.base = cpu;
    }
    /// One look. `elapsed` is the time since the one before, `beat` what came in it, and `cpu` the processor time of the
    /// process so far. `stopped` costs more and is asked only when a verdict can be near.
    pub fn step(
        &mut self,
        elapsed: Duration,
        beat: Option<Beat>,
        cpu: Option<Duration>,
        stopped: impl FnOnce() -> Option<Stopped>,
    ) -> Verdict {
        if let Some(beat) = beat {
            self.begin(Some(cpu));
            self.busy = beat.busy.unwrap_or_default().min(LONGEST_BUSY);
            self.judged = false;
            self.unwatched = false;
            return match self.hang.take() {
                Some(silent) => Verdict::Recovered { silent },
                None => Verdict::Fine,
            };
        }
        let is_late = elapsed > LATE;
        if is_late && self.limit_alone {
            // Only the time before this look counts for nothing. A silence that began again each time would never reach the
            // limit of a long start on a machine that often keeps the caller waiting.
            return Verdict::Fine;
        }
        if is_late || self.base.is_none() {
            self.begin(Some(cpu));
            return Verdict::Fine;
        }
        let announced = elapsed.min(self.busy);
        if !announced.is_zero() {
            self.busy -= announced;
            self.begin(Some(cpu));
        }
        let silent = elapsed - announced;
        self.silence += silent;
        if let Some(hang) = &mut self.hang {
            *hang += silent;
        }
        self.longest = self
            .longest
            .max(self.silence)
            .max(self.hang.unwrap_or_default());
        if self.judged || self.silence < self.limit / 2 {
            return Verdict::Fine;
        }
        if let Some(why) = stopped() {
            self.begin(Some(cpu));
            if self.unwatched {
                return Verdict::Fine;
            }
            self.unwatched = true;
            return Verdict::Unwatched(why);
        }
        let spent = cpu
            .zip(self.base.flatten())
            .map(|(now, before)| now.saturating_sub(before));
        // It waits, or it had its full time and did not come back. In between it may only get too little of the processor.
        let sure =
            self.limit_alone || spent.is_some_and(|spent| spent < IDLE || spent >= self.limit);
        if self.silence < self.limit || !(sure || self.silence >= self.limit * PATIENCE) {
            return Verdict::Fine;
        }
        self.judged = true;
        let silent = *self.hang.get_or_insert(self.silence);
        Verdict::Hung { silent, cpu: spent }
    }
    /// Whether it was reported as a hang and has not beaten since.
    pub fn is_hung(&self) -> bool {
        self.hang.is_some()
    }
    /// The longest silence since `connected`, or since the start before it. What the process announced does not count, nor
    /// does the time before a look that came late.
    pub fn longest(&self) -> Duration {
        self.longest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Duration = Duration::from_millis(500);
    const LIMIT: Duration = Duration::from_secs(10);

    fn seconds(seconds: f64) -> Duration {
        Duration::from_secs_f64(seconds)
    }
    fn running() -> Option<Stopped> {
        None
    }

    /// A process that is looked at every half second. Its processor time grows by `work` of the time that passes.
    struct Looks {
        watch: Watch,
        time: Duration,
        work: Option<f64>,
        cpu: Duration,
    }
    impl Looks {
        /// The first look, with which its silence begins.
        fn new(watch: Watch, work: Option<f64>) -> Self {
            let mut looks = Self {
                watch,
                time: Duration::ZERO,
                work,
                cpu: Duration::from_secs(7),
            };
            assert_eq!(looks.look(LOOK, None, running), Verdict::Fine);
            looks.time = Duration::ZERO;
            looks
        }
        fn look(
            &mut self,
            elapsed: Duration,
            beat: Option<Beat>,
            stopped: impl FnOnce() -> Option<Stopped>,
        ) -> Verdict {
            self.time += elapsed;
            self.cpu += elapsed.mul_f64(self.work.unwrap_or_default());
            let cpu = self.work.map(|_| self.cpu);
            self.watch.step(elapsed, beat, cpu, stopped)
        }
        fn beat(&mut self, busy: Option<Duration>) -> Verdict {
            let verdict = self.look(Duration::ZERO, Some(Beat { busy }), running);
            self.time = Duration::ZERO;
            verdict
        }
        /// Every verdict but `Fine` and when it came, in looks without a beat up to `until`.
        fn silent_until(&mut self, until: f64) -> Vec<(f64, Verdict)> {
            let mut verdicts = Vec::new();
            while self.time < seconds(until) {
                let verdict = self.look(LOOK, None, running);
                if verdict != Verdict::Fine {
                    verdicts.push((self.time.as_secs_f64(), verdict));
                }
            }
            verdicts
        }
    }
    fn hung(at: f64, silent: f64, cpu: Option<f64>) -> (f64, Verdict) {
        let verdict = Verdict::Hung {
            silent: seconds(silent),
            cpu: cpu.map(seconds),
        };
        (at, verdict)
    }

    #[test]
    fn a_silent_process_that_waits_is_judged_once_at_the_limit() {
        let mut looks = Looks::new(Watch::new(LIMIT), Some(0.0));
        assert_eq!(looks.silent_until(100.0), [hung(10.0, 10.0, Some(0.0))]);
        assert_eq!(looks.watch.longest(), seconds(100.0));
        assert_eq!(
            looks.beat(None),
            Verdict::Recovered {
                silent: seconds(100.0)
            }
        );
        assert_eq!(looks.beat(None), Verdict::Fine);
        assert_eq!(looks.silent_until(12.0), [hung(10.0, 10.0, Some(0.0))]);
        assert_eq!(looks.watch.longest(), seconds(100.0));
    }

    #[test]
    fn beats_keep_the_silence_short() {
        let mut looks = Looks::new(Watch::new(LIMIT), Some(0.0));
        for _ in 0..20 {
            assert_eq!(looks.beat(None), Verdict::Fine);
            assert_eq!(looks.silent_until(9.5), []);
        }
        assert_eq!(looks.watch.longest(), seconds(9.5));
    }

    #[test]
    fn a_look_that_comes_late_starts_the_silence_again() {
        let mut looks = Looks::new(Watch::new(LIMIT), Some(0.0));
        assert_eq!(looks.silent_until(9.5), []);
        assert_eq!(looks.look(seconds(60.0), None, running), Verdict::Fine);
        looks.time = Duration::ZERO;
        assert_eq!(looks.silent_until(12.0), [hung(10.0, 10.0, Some(0.0))]);
        // One second is not late.
        let mut looks = Looks::new(Watch::new(LIMIT), Some(0.0));
        let verdicts: Vec<_> = (0..10).map(|_| looks.look(LATE, None, running)).collect();
        assert_eq!(verdicts[..9], [Verdict::Fine; 9]);
        assert_eq!((10.0, verdicts[9]), hung(10.0, 10.0, Some(0.0)));
    }

    #[test]
    fn a_silent_process_that_works_gets_more_time_unless_it_had_all_of_it() {
        for (work, at) in [(Some(0.2), 30.0), (None, 30.0), (Some(1.0), 10.0)] {
            let mut looks = Looks::new(Watch::new(LIMIT), work);
            let cpu = work.map(|work| at * work);
            let expected = [hung(at, at, cpu)];
            assert_eq!(looks.silent_until(40.0), expected, "{work:?}");
        }
        // Two threads that work have the processor time of the limit before the limit.
        let mut looks = Looks::new(Watch::new(LIMIT), Some(2.0));
        assert_eq!(looks.silent_until(40.0), [hung(10.0, 10.0, Some(20.0))]);
    }

    #[test]
    fn an_announcement_is_used_up_before_the_silence() {
        for (busy, at) in [(8.0, 18.0), (3600.0, 40.0)] {
            for work in [Some(0.0), None] {
                let mut looks = Looks::new(Watch::new(LIMIT), work);
                assert_eq!(looks.beat(Some(seconds(busy))), Verdict::Fine);
                let patience = if work.is_some() { 0.0 } else { 20.0 };
                assert_eq!(
                    looks.silent_until(70.0),
                    [hung(at + patience, 10.0 + patience, work)]
                );
            }
        }
        // What the process did while it was busy says nothing about the silence after it.
        let mut looks = Looks::new(Watch::new(LIMIT), Some(0.5));
        looks.beat(Some(seconds(8.0)));
        assert_eq!(looks.silent_until(8.0), []);
        looks.work = Some(0.0);
        assert_eq!(looks.silent_until(40.0), [hung(18.0, 10.0, Some(0.0))]);
        // A beat without one ends it.
        looks.beat(Some(seconds(8.0)));
        looks.beat(None);
        assert_eq!(looks.silent_until(12.0), [hung(10.0, 10.0, Some(0.0))]);
    }

    #[test]
    fn a_process_that_cannot_run_is_not_judged() {
        for why in [Stopped::Debugger, Stopped::Suspended] {
            let mut looks = Looks::new(Watch::new(LIMIT), Some(0.0));
            let mut verdicts = Vec::new();
            while looks.time < seconds(10.0) {
                let stopped = looks.time + LOOK < seconds(9.6);
                let verdict = looks.look(LOOK, None, || stopped.then_some(why));
                if verdict != Verdict::Fine {
                    verdicts.push(verdict);
                }
            }
            assert_eq!(verdicts, [Verdict::Unwatched(why)]);
            assert_eq!(looks.beat(None), Verdict::Fine);
            // The next stop is told again, but only once however long it is. A process that goes on afterwards without a beat is
            // judged.
            let verdicts: Vec<_> = (0..60)
                .map(|_| looks.look(LOOK, None, || Some(why)))
                .collect();
            let told: Vec<_> = (verdicts.iter().enumerate())
                .filter(|(_, verdict)| **verdict != Verdict::Fine)
                .collect();
            assert_eq!(told, [(9, &Verdict::Unwatched(why))]);
            looks.time = Duration::ZERO;
            assert_eq!(looks.silent_until(12.0), [hung(10.0, 10.0, Some(0.0))]);
        }
    }

    #[test]
    fn a_process_is_asked_only_when_a_verdict_can_be_near() {
        let mut looks = Looks::new(Watch::new(LIMIT), Some(0.0));
        let mut asked = Vec::new();
        for _ in 0..40 {
            let at = looks.time + LOOK;
            looks.look(LOOK, None, || {
                asked.push(at.as_secs_f64());
                None
            });
        }
        let expected: Vec<_> = (10..=20).map(|half| f64::from(half) / 2.0).collect();
        assert_eq!(asked, expected);
    }

    #[test]
    fn the_start_has_a_limit_of_its_own() {
        let mut looks = Looks::new(Watch::new(seconds(45.0)), Some(0.0));
        assert_eq!(looks.silent_until(60.0), [hung(45.0, 45.0, Some(0.0))]);
        let mut looks = Looks::new(Watch::new(seconds(45.0)), Some(0.0));
        assert_eq!(looks.silent_until(44.0), []);
        assert_eq!(looks.watch.longest(), seconds(44.0));
        assert_eq!(looks.watch.connected(LIMIT), Verdict::Fine);
        assert_eq!(looks.look(LOOK, None, running), Verdict::Fine);
        looks.time = Duration::ZERO;
        assert_eq!(looks.silent_until(12.0), [hung(10.0, 10.0, Some(0.0))]);
        assert_eq!(looks.watch.longest(), seconds(12.0));
    }

    #[test]
    fn a_start_with_a_fixed_time_is_judged_at_its_limit_whatever_the_process_computed() {
        let limit = seconds(120.0);
        // Nothing, one second in all, and nobody can tell.
        for work in [Some(0.0), Some(1.0 / 120.0), None] {
            let mut looks = Looks::new(Watch::with_fixed_start(limit), work);
            assert_eq!(looks.silent_until(119.5), [], "{work:?}");
            assert_eq!(looks.look(seconds(0.4), None, running), Verdict::Fine);
            let Verdict::Hung { silent, .. } = looks.look(seconds(0.1), None, running) else {
                panic!("{work:?}: no verdict at the limit");
            };
            assert_eq!(silent, limit);
            assert_eq!(looks.silent_until(400.0), [], "{work:?}");
        }
        // A look that comes late takes nothing from the time before it, and the time that it missed does not count.
        let mut looks = Looks::new(Watch::with_fixed_start(limit), Some(0.0));
        for minute in [60.0, 119.5] {
            assert_eq!(looks.silent_until(minute), []);
            assert_eq!(looks.look(seconds(300.0), None, running), Verdict::Fine);
            looks.time = seconds(minute);
        }
        assert_eq!(looks.silent_until(200.0), [hung(120.0, 120.0, Some(0.0))]);
        // Ready before that, it is watched as any other process, and has its patience again.
        let mut looks = Looks::new(Watch::with_fixed_start(limit), Some(0.2));
        assert_eq!(looks.silent_until(119.5), []);
        assert_eq!(looks.watch.connected(LIMIT), Verdict::Fine);
        assert_eq!(looks.look(LOOK, None, running), Verdict::Fine);
        looks.time = Duration::ZERO;
        assert_eq!(looks.silent_until(40.0), [hung(30.0, 30.0, Some(6.0))]);
    }

    #[test]
    fn a_handshake_ends_a_hang_of_the_start_and_the_next_silence_is_judged_again() {
        let mut looks = Looks::new(Watch::new(seconds(3.0)), Some(0.0));
        assert_eq!(looks.silent_until(5.0), [hung(3.0, 3.0, Some(0.0))]);
        assert_eq!(
            looks.watch.connected(LIMIT),
            Verdict::Recovered {
                silent: seconds(5.0)
            }
        );
        assert_eq!(looks.look(LOOK, None, running), Verdict::Fine);
        looks.time = Duration::ZERO;
        assert_eq!(looks.silent_until(30.0), [hung(10.0, 10.0, Some(0.0))]);
        // Only the silence after the handshake.
        assert_eq!(looks.watch.longest(), seconds(30.0));
    }

    #[test]
    fn a_silence_that_starts_again_can_be_judged_again() {
        let mut looks = Looks::new(Watch::new(LIMIT), Some(0.0));
        assert_eq!(looks.silent_until(12.0), [hung(10.0, 10.0, Some(0.0))]);
        looks.watch.restart_silence();
        assert_eq!(looks.look(LOOK, None, running), Verdict::Fine);
        // The report tells the whole silence.
        assert_eq!(looks.silent_until(30.0), [hung(22.5, 22.0, Some(0.0))]);
        assert_eq!(
            looks.beat(None),
            Verdict::Recovered {
                silent: seconds(29.5)
            }
        );
    }
}
