// SPDX-License-Identifier: GPL-3.0-or-later
//! Which instance of the launch plan starts next. This part knows no process and reads no clock: the loop in `runtime.rs`
//! says what happened, and every time is the one since that loop began.
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// Its turn has not come yet.
    Queued,
    Running,
    /// It has ended or could not start.
    Stopped,
}

/// The state of every instance, by its place in the plan.
pub struct Instances {
    slots: Vec<Slot>,
    /// The instance that started last, while the next start waits for it, and until when it does.
    awaited: Option<(usize, Duration)>,
}

impl Instances {
    pub fn new(count: usize) -> Self {
        Self {
            slots: vec![Slot::Queued; count],
            awaited: None,
        }
    }

    /// The instance to start now, in the order of the plan. The next one starts when the one before is ready, has exited or
    /// has used up its time.
    pub fn due(&self) -> Option<usize> {
        match self.awaited {
            Some(_) => None,
            None => self.slots.iter().position(|slot| *slot == Slot::Queued),
        }
    }

    /// The instance that was not ready in time. Each one is named once, and the next start no longer waits for it.
    pub fn overdue(&mut self, now: Duration) -> Option<usize> {
        self.awaited
            .take_if(|(_, until)| now >= *until)
            .map(|(place, _)| place)
    }

    /// The process of this instance runs. The next start waits for it until this time at most.
    pub fn started(&mut self, place: usize, until: Duration) {
        self.slots[place] = Slot::Running;
        self.awaited = Some((place, until));
    }

    /// The instance is ready, or its process has exited.
    pub fn released(&mut self, place: usize) {
        self.awaited.take_if(|(awaited, _)| *awaited == place);
    }

    /// Nothing more comes of this start, or the instance could not start at all.
    pub fn ended(&mut self, place: usize) {
        self.released(place);
        self.slots[place] = Slot::Stopped;
    }

    /// How long the loop may wait for something to happen, at most until its next look at `look`: until the start that waits
    /// is due, or not at all if a start is due now. `None` when it is over, and the loop must not wait at all.
    pub fn wait(&self, now: Duration, look: Duration) -> Option<Duration> {
        if self.over() {
            return None;
        }
        let until = match self.awaited {
            Some((_, until)) => until.min(look),
            None if self.due().is_some() => now,
            None => look,
        };
        Some(until.saturating_sub(now))
    }

    /// Nothing runs, and nothing is to start any more.
    pub fn over(&self) -> bool {
        self.slots.iter().all(|slot| *slot == Slot::Stopped)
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

    /// Three instances, of which the first one has started and gets 30 s.
    fn first_started() -> Instances {
        let mut instances = Instances::new(3);
        assert_eq!(instances.wait(at(1), LOOK), Some(Duration::ZERO));
        assert_eq!(instances.due(), Some(0));
        instances.started(0, at(30));
        assert_eq!(instances.due(), None);
        assert_eq!(instances.wait(at(1), LOOK), Some(at(29)));
        assert_eq!(instances.wait(at(1), at(2)), Some(at(1)));
        instances
    }

    #[test]
    fn the_next_one_starts_when_the_one_before_is_ready_has_exited_or_took_too_long() {
        // Ready or exited.
        let mut instances = first_started();
        assert_eq!(instances.overdue(at(29)), None);
        instances.released(0);
        assert_eq!(instances.wait(at(29), LOOK), Some(Duration::ZERO));
        assert_eq!(instances.due(), Some(1));
        assert_eq!(instances.overdue(at(31)), None);

        // Too late, which is said once.
        let mut instances = first_started();
        assert_eq!(instances.overdue(at(30)), Some(0));
        assert_eq!(instances.overdue(at(30)), None);
        assert_eq!(instances.due(), Some(1));

        // Ended, or not started at all.
        let mut instances = first_started();
        instances.ended(0);
        assert_eq!(instances.due(), Some(1));
        instances.ended(1);
        assert_eq!(instances.due(), Some(2));
    }

    #[test]
    fn what_happens_to_an_earlier_one_does_not_release_the_next_start() {
        let mut instances = first_started();
        assert_eq!(instances.overdue(at(30)), Some(0));
        instances.started(1, at(60));
        // It is ready after all, and ends.
        instances.released(0);
        instances.ended(0);
        assert_eq!(instances.due(), None);
        assert_eq!(instances.wait(at(40), LOOK), Some(at(20)));
        instances.released(1);
        assert_eq!(instances.due(), Some(2));
    }

    #[test]
    fn it_is_over_when_every_one_has_ended_and_none_is_left_to_start() {
        assert!(Instances::new(0).over());
        assert_eq!(Instances::new(0).wait(at(0), LOOK), None);
        let mut instances = first_started();
        instances.ended(0);
        assert!(!instances.over());
        instances.started(1, at(30));
        instances.released(1);
        instances.started(2, at(30));
        instances.ended(2);
        // The second one still runs, and nothing is to do before something happens but the next look.
        assert!(!instances.over());
        assert_eq!(instances.due(), None);
        assert_eq!(instances.wait(at(5), LOOK), Some(at(95)));
        // Its end is the last thing: the loop does not wait for its next look.
        instances.ended(1);
        assert!(instances.over());
        assert_eq!(instances.wait(at(5), LOOK), None);
        // The only start fails.
        let mut instances = Instances::new(1);
        instances.ended(0);
        assert_eq!(instances.wait(at(0), LOOK), None);
    }
}
