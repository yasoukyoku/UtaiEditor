// SPDX-License-Identifier: GPL-3.0-or-later
//! One dump at a time. Two threads write dumps, that of the server and that of a process that hangs, and DbgHelp can do only
//! one thing at a time. A process that asks for its dump goes first: it stands still until it has it.
use super::requests::Failure;
use std::{
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::ERROR_BUSY;

/// How often the dump of a process that hangs looks whether it is still wanted while it waits for its turn.
const LOOK_EVERY: Duration = Duration::from_millis(50);

/// Why the dump of a process that hangs is given up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// It took too long.
    Limit,
    /// A process asked for a dump.
    Request,
}

/// Asks a dump to stop. The first reason stays.
#[derive(Default)]
pub struct Stop {
    reason: OnceLock<Reason>,
    /// The dump has had its turn. Only changed under the lock of the turns.
    began: AtomicBool,
    /// Its limit is over, also if a request stopped it before.
    late: AtomicBool,
}

impl Stop {
    pub fn ask(&self, reason: Reason) {
        let _ = self.reason.set(reason);
    }

    pub fn reason(&self) -> Option<Reason> {
        self.reason.get().copied()
    }

    /// Whether its limit is over. Then everything that the dump still does is cut short.
    pub fn is_late(&self) -> bool {
        self.late.load(Relaxed)
    }
}

/// Why a dump has no turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoTurn {
    /// Its limit came while another dump had the turn.
    Late,
    /// The dump that has the turn was given up and left to its thread, which may never give the turn back.
    LeftBehind,
}

/// What a dump that has no turn because of [`NoTurn::LeftBehind`] says.
pub fn held_by_one_left_behind() -> Failure {
    Failure {
        call: "MiniDumpWriteDump",
        os_error: ERROR_BUSY,
        detail: "a dump that was left to its thread still holds DbgHelp".into(),
    }
}

#[derive(Default)]
pub struct Turns {
    state: Mutex<State>,
    over: Condvar,
}

#[derive(Default)]
struct State {
    taken: bool,
    /// Stops the dump that is being written, if that is the one of a process that hangs.
    gives_way: Option<Arc<Stop>>,
    /// The server waits for its turn.
    is_urgent: bool,
    /// The dump that has the turn was given up. Until its thread comes back, every other dump fails at once.
    left_behind: bool,
    /// How often a dump of a process that hangs found the turn taken: once when it began to wait, and again each time it
    /// woke up to look whether it was still wanted.
    #[cfg(test)]
    waits: usize,
    /// How often a start found the turn taken.
    #[cfg(test)]
    starts_held_up: usize,
    /// How many processes were created while their start held the turn.
    #[cfg(test)]
    created_while_held: usize,
}

/// Dropping it ends the turn.
pub struct Turn(Arc<Turns>);

/// What the start of a process finds when it asks for the turn.
pub enum ForAStart {
    /// No dump is written until this is dropped.
    Free(Turn),
    /// A dump is being written, or the server waits for its turn.
    Taken,
    /// The dump that has the turn was given up and left to its thread, which may never give it back.
    LeftBehind,
}

impl Turns {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// For a process that asked. The dump of a process that hangs is stopped for it. [`NoTurn::Late`]: that dump did not end in
    /// time.
    pub fn urgent(self: &Arc<Self>, limit: Duration) -> Result<Turn, NoTurn> {
        let deadline = Instant::now() + limit;
        let mut state = self.lock();
        state.is_urgent = true;
        if let Some(stop) = &state.gives_way {
            stop.ask(Reason::Request);
        }
        while state.taken && !state.left_behind {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self
                .over
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        state.is_urgent = false;
        if state.left_behind {
            return Err(NoTurn::LeftBehind);
        }
        if state.taken {
            return Err(NoTurn::Late);
        }
        state.taken = true;
        Ok(Turn(self.clone()))
    }

    /// For a process that hangs, as soon as nobody else writes or waits. Its stop ends the wait.
    pub fn patient(self: &Arc<Self>, stop: &Arc<Stop>) -> Result<Turn, NoTurn> {
        let mut state = self.lock();
        loop {
            // Only its limit can stop a dump that waits: a request stops the dump in `gives_way`, which is set below only once
            // this one has the turn, and each dump waits for its turn once.
            if stop.reason().is_some() {
                return Err(NoTurn::Late);
            }
            if state.left_behind {
                return Err(NoTurn::LeftBehind);
            }
            if !state.taken && !state.is_urgent {
                break;
            }
            #[cfg(test)]
            {
                state.waits += 1;
            }
            state = self
                .over
                .wait_timeout(state, LOOK_EVERY)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        state.taken = true;
        state.gives_way = Some(stop.clone());
        stop.began.store(true, Relaxed);
        Ok(Turn(self.clone()))
    }

    /// For the start of a process, without waiting: only while no dump is written and the server does not wait. While Windows
    /// writes a dump, the error mode of the guardian lacks `SEM_NOGPFAULTERRORBOX` for some milliseconds, and a process that
    /// is created then inherits that mode. The start holds the turn until its process is created; a dump that comes meanwhile
    /// waits that long.
    pub fn for_a_start(self: &Arc<Self>) -> ForAStart {
        let mut state = self.lock();
        if state.left_behind {
            return ForAStart::LeftBehind;
        }
        if state.taken || state.is_urgent {
            #[cfg(test)]
            {
                state.starts_held_up += 1;
            }
            return ForAStart::Taken;
        }
        state.taken = true;
        ForAStart::Free(Turn(self.clone()))
    }

    /// How often a start found the turn taken.
    #[cfg(test)]
    pub fn starts_held_up(&self) -> usize {
        self.lock().starts_held_up
    }

    /// How many processes were created while their start held the turn.
    #[cfg(test)]
    pub fn created_while_held(&self) -> usize {
        self.lock().created_while_held
    }

    /// Asks the dump of a process that hangs to stop because its limit is over, and wakes it if it waits for its turn. The
    /// result is whether it has not had its turn, so that it never began.
    pub fn stop_at_limit(&self, stop: &Stop) -> bool {
        let state = self.lock();
        stop.ask(Reason::Limit);
        stop.late.store(true, Relaxed);
        let began = stop.began.load(Relaxed);
        drop(state);
        self.over.notify_all();
        !began
    }

    /// Calls `f` if the dump with this stop has the turn now, and gives what it says. The turn stays meanwhile, so the dump
    /// cannot go on to something else.
    pub fn while_held(&self, stop: &Arc<Stop>, f: impl FnOnce() -> bool) -> bool {
        let state = self.lock();
        let holder = state.gives_way.as_ref();
        holder.is_some_and(|holder| Arc::ptr_eq(holder, stop)) && f()
    }

    /// The dump with this stop was given up, and its thread is left to itself. If that thread has the turn, it may never give
    /// it back, and DbgHelp may never be free again. Until it does, every dump fails at once instead of waiting for nothing.
    pub fn left_behind(&self, stop: &Arc<Stop>) {
        let mut state = self.lock();
        let holder = state.gives_way.as_ref();
        if holder.is_some_and(|holder| Arc::ptr_eq(holder, stop)) {
            state.left_behind = true;
            drop(state);
            self.over.notify_all();
        }
    }

    /// How often a dump of a process that hangs found the turn taken, counted at each look while it waits (see `State`).
    /// Once it waits, it does nothing that a cancel of its file operations could end.
    #[cfg(test)]
    pub fn waits(&self) -> usize {
        self.lock().waits
    }
}

impl Turn {
    /// Notes that the process of the start that holds this turn has been created.
    #[cfg(test)]
    pub fn created(&self) {
        self.0.lock().created_while_held += 1;
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.taken = false;
        state.gives_way = None;
        state.left_behind = false;
        drop(state);
        self.0.over.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, thread};

    const LONG: Duration = Duration::from_secs(60);
    const SHORT: Duration = Duration::from_millis(200);

    #[test]
    fn a_process_that_hangs_waits_for_its_turn_and_can_give_it_up() {
        let turns = Arc::new(Turns::default());
        let other = turns.urgent(LONG).unwrap();
        let start = |stop: &Arc<Stop>| {
            let (told, tells) = mpsc::channel();
            let (turns, stop) = (turns.clone(), stop.clone());
            thread::spawn(move || told.send(turns.patient(&stop)));
            tells
        };
        let [first, second] = [Arc::new(Stop::default()), Arc::new(Stop::default())];
        let (of_the_first, of_the_second) = (start(&first), start(&second));
        assert!(of_the_first.recv_timeout(SHORT).is_err());
        assert!(of_the_second.try_recv().is_err());
        first.ask(Reason::Limit);
        let turn = of_the_first.recv_timeout(LONG).unwrap();
        assert_eq!(turn.err(), Some(NoTurn::Late));
        assert!(of_the_second.try_recv().is_err());
        drop(other);
        let turn = of_the_second.recv_timeout(LONG).unwrap();
        assert!(turn.is_ok());
        drop(turn);
        // What asks after that has nobody to stop any more.
        drop(turns.urgent(LONG).unwrap());
        assert_eq!(second.reason(), None);
    }

    #[test]
    fn a_process_that_asks_goes_first() {
        let turns = Arc::new(Turns::default());
        let stop = Arc::new(Stop::default());
        let turn = turns.patient(&stop).unwrap();
        // This one does not listen.
        assert_eq!(turns.urgent(SHORT).err(), Some(NoTurn::Late));
        assert_eq!(stop.reason(), Some(Reason::Request));
        // The reason stays the first one.
        stop.ask(Reason::Limit);
        assert_eq!(stop.reason(), Some(Reason::Request));
        drop(turn);

        let [stop, next] = [Arc::new(Stop::default()), Arc::new(Stop::default())];
        let turn = turns.patient(&stop).unwrap();
        let (told, tells) = mpsc::channel();
        thread::spawn({
            let (turns, told) = (turns.clone(), told.clone());
            move || told.send(("urgent", turns.urgent(LONG)))
        });
        let deadline = Instant::now() + LONG;
        while stop.reason().is_none() {
            assert!(Instant::now() < deadline, "nobody asked it to stop");
            thread::sleep(Duration::from_millis(5));
        }
        // Now that one waits, and another process hangs.
        thread::spawn({
            let next = next.clone();
            move || told.send(("patient", turns.patient(&next)))
        });
        assert!(tells.recv_timeout(SHORT).is_err());
        drop(turn);
        for name in ["urgent", "patient"] {
            let (who, turn) = tells.recv_timeout(LONG).unwrap();
            assert_eq!((who, turn.is_ok()), (name, true));
            assert!(tells.recv_timeout(SHORT).is_err());
        }
        assert_eq!(next.reason(), None);
    }

    #[test]
    fn only_the_dump_that_has_the_turn_is_reached_while_it_has_it() {
        let turns = Arc::new(Turns::default());
        let [stop, other] = [Arc::new(Stop::default()), Arc::new(Stop::default())];
        let reached = |stop| {
            let mut reached = false;
            let said = turns.while_held(stop, || {
                reached = true;
                true
            });
            assert_eq!(said, reached);
            reached
        };
        assert!(!reached(&stop));
        let turn = turns.patient(&stop).unwrap();
        assert!(reached(&stop));
        assert!(!reached(&other));
        drop(turn);
        // Once it has given the turn back, it goes on with its file, which is no longer cancelled.
        assert!(!reached(&stop));
        assert_eq!(stop.reason(), None);
    }

    #[test]
    fn a_dump_that_waits_is_stopped_only_by_its_limit_and_then_is_late() {
        let turns = Arc::new(Turns::default());
        let other = turns.urgent(LONG).unwrap();
        let stop = Arc::new(Stop::default());
        let (told, tells) = mpsc::channel();
        thread::spawn({
            let (turns, stop) = (turns.clone(), stop.clone());
            move || told.send(turns.patient(&stop).err())
        });
        assert!(tells.recv_timeout(SHORT).is_err());
        assert!(!stop.is_late());
        assert!(turns.stop_at_limit(&stop));
        assert!(stop.is_late());
        assert_eq!(tells.recv_timeout(LONG).unwrap(), Some(NoTurn::Late));
        drop(other);
    }

    #[test]
    fn a_start_takes_the_turn_only_while_no_dump_is_written_and_the_dumps_wait_for_it() {
        let turns = Arc::new(Turns::default());
        let is = |found: ForAStart| match found {
            ForAStart::Free(_) => "free",
            ForAStart::Taken => "taken",
            ForAStart::LeftBehind => "leftBehind",
        };
        // The server writes a dump.
        let dump = turns.urgent(Duration::ZERO).unwrap();
        assert_eq!(is(turns.for_a_start()), "taken");
        drop(dump);
        // So does the thread of a process that hangs.
        let stop = Arc::new(Stop::default());
        let dump = turns.patient(&stop).unwrap();
        assert_eq!(is(turns.for_a_start()), "taken");
        drop(dump);
        let ForAStart::Free(start) = turns.for_a_start() else {
            panic!("nobody writes a dump");
        };
        assert_eq!(is(turns.for_a_start()), "taken");
        // A dump waits until the process is created.
        let (told, tells) = mpsc::channel();
        thread::spawn({
            let turns = turns.clone();
            move || told.send(turns.urgent(LONG).is_ok())
        });
        assert!(tells.recv_timeout(SHORT).is_err());
        drop(start);
        assert!(tells.recv_timeout(LONG).unwrap());
        // A dump that was left behind with the turn may never give it back.
        let dump = turns.patient(&stop).unwrap();
        turns.left_behind(&stop);
        assert_eq!(is(turns.for_a_start()), "leftBehind");
        drop(dump);
        assert_eq!(is(turns.for_a_start()), "free");
    }

    #[test]
    fn a_dump_that_is_left_behind_with_the_turn_lets_the_others_fail_at_once_until_it_comes_back() {
        let turns = Arc::new(Turns::default());
        let [stop, other] = [Arc::new(Stop::default()), Arc::new(Stop::default())];
        let turn = turns.patient(&stop).unwrap();
        // One that does not have the turn changes nothing.
        turns.left_behind(&other);
        assert_eq!(turns.urgent(Duration::ZERO).err(), Some(NoTurn::Late));
        // The server waits already, and does not wait for nothing.
        let (told, tells) = mpsc::channel();
        thread::spawn({
            let turns = turns.clone();
            move || told.send(turns.urgent(LONG).err())
        });
        assert!(tells.recv_timeout(SHORT).is_err());
        turns.left_behind(&stop);
        assert_eq!(tells.recv_timeout(LONG).unwrap(), Some(NoTurn::LeftBehind));
        assert_eq!(turns.urgent(SHORT).err(), Some(NoTurn::LeftBehind));
        let (told, tells) = mpsc::channel();
        thread::spawn({
            let (turns, other) = (turns.clone(), other.clone());
            move || told.send(turns.patient(&other).err())
        });
        assert_eq!(tells.recv_timeout(LONG).unwrap(), Some(NoTurn::LeftBehind));
        // Its thread came back after all.
        drop(turn);
        assert!(turns.urgent(Duration::ZERO).is_ok());
    }
}
