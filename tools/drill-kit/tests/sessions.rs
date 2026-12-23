// SPDX-License-Identifier: GPL-3.0-or-later
//! The owners of audio sessions, from made-up lists of sessions and processes.
#![cfg(windows)]
use std::{cell::Cell, sync::mpsc, time::Duration};
use utai_drill_kit::{
    Error,
    processes::{CallError, Identity, Process},
    sessions::{Seen, Session, Watch},
};
use utai_harness::Deadline;

const SHELL: Identity = Identity {
    pid: 10,
    start: 100,
};
fn process(pid: u32, parent: u32, start: u64) -> Process {
    Process {
        pid,
        parent,
        start: Ok(start),
        name: "made-up.exe".into(),
        image: Ok("made-up.exe".into()),
    }
}
/// The shell, its browser process with an audio process below that, and a program of somebody else.
fn processes() -> Vec<Process> {
    vec![
        process(1, 0, 1),
        process(SHELL.pid, 1, SHELL.start),
        process(11, SHELL.pid, 110),
        process(12, 11, 120),
        process(30, 1, 50),
    ]
}
fn session(pid: u32, active: bool) -> Session {
    Session { pid, active }
}
fn seen(looks: &[&[Session]]) -> Seen {
    let mut seen = Seen::default();
    for look in looks {
        seen.add(SHELL, Ok(look.to_vec()), || Ok(processes()));
    }
    seen
}
fn owners(seen: &Seen) -> Vec<(u32, bool)> {
    seen.owners
        .iter()
        .map(|(owner, active)| (owner.pid, *active))
        .collect()
}

#[test]
fn only_the_shell_and_the_processes_below_it_are_owners() {
    // Zero is the system's own.
    let all = seen(&[&[
        session(0, true),
        session(12, false),
        session(30, true),
        session(SHELL.pid, true),
    ]]);
    assert_eq!(owners(&all), [(SHELL.pid, true), (12, false)]);
    assert_eq!((all.looks, all.failed, all.unknown), (1, 0, 0));
    assert_eq!(owners(&seen(&[&[session(0, true), session(30, true)]])), []);
}

#[test]
fn a_session_that_was_active_once_stays_active_in_the_record() {
    let looks: [&[Session]; 4] = [
        &[session(12, false)],
        &[session(12, true), session(12, false)],
        &[session(12, false)],
        &[],
    ];
    let all = seen(&looks);
    assert_eq!(owners(&all), [(12, true)]);
    assert_eq!(all.looks, 4);
}

#[test]
fn the_processes_are_listed_only_for_a_new_owner() {
    let lists = Cell::new(0);
    let mut all = Seen::default();
    let mut look = |pids: &[u32]| {
        let sessions = pids.iter().map(|pid| session(*pid, true)).collect();
        all.add(SHELL, Ok(sessions), || {
            lists.set(lists.get() + 1);
            Ok(processes())
        });
        lists.get()
    };
    assert_eq!(look(&[0]), 0);
    assert_eq!(look(&[30]), 1);
    assert_eq!(look(&[30, 0]), 1);
    assert_eq!(look(&[30, 12]), 2);
    assert_eq!(look(&[]), 2);
    // An owner that went away and came back may be another process with the same pid.
    assert_eq!(look(&[30]), 3);
}

#[test]
fn a_pid_that_passed_to_the_shell_is_not_taken_for_the_program_before() {
    let mut all = Seen::default();
    all.add(SHELL, Ok(vec![session(30, true)]), || Ok(processes()));
    all.add(SHELL, Ok(vec![]), || Ok(processes()));
    all.add(SHELL, Ok(vec![session(30, true)]), || {
        Ok(vec![
            process(SHELL.pid, 1, SHELL.start),
            process(30, SHELL.pid, 200),
        ])
    });
    let owner = Identity {
        pid: 30,
        start: 200,
    };
    assert_eq!(all.owners.into_iter().collect::<Vec<_>>(), [(owner, true)]);
}

#[test]
fn an_owner_that_has_ended_is_counted_once_as_unknown() {
    let all = seen(&[&[session(77, true)], &[session(77, false)]]);
    assert_eq!((all.unknown, owners(&all)), (1, vec![]));
}

#[test]
fn a_failed_look_and_a_failed_process_list_are_counted_and_the_next_look_asks_again() {
    let mut all = Seen::default();
    all.add(SHELL, Err(Error::data("look", "sessions")), || {
        Ok(processes())
    });
    all.add(SHELL, Ok(vec![session(12, true)]), || {
        Err(Error::data("list", "processes"))
    });
    assert_eq!((all.looks, all.failed), (0, 2));
    assert_eq!(all.error.as_ref().unwrap().step, "list");
    assert_eq!(owners(&all), []);
    all.add(SHELL, Ok(vec![session(12, true)]), || Ok(processes()));
    assert_eq!((all.looks, owners(&all)), (1, vec![(12, true)]));
}

#[test]
fn a_look_fails_while_a_start_time_hides_whether_an_owner_is_the_shells() {
    let unread = Err(CallError {
        call: "OpenProcess",
        number: 5,
    });
    // The browser process or the audio process below it: either leads from the owner to the shell.
    for hidden in [11, 12] {
        let mut all = Seen::default();
        let sessions = || Ok(vec![session(SHELL.pid, false), session(12, true)]);
        all.add(SHELL, sessions(), || {
            let mut list = processes();
            let process = list.iter_mut().find(|process| process.pid == hidden);
            process.unwrap().start = unread;
            Ok(list)
        });
        assert_eq!((all.looks, all.failed, all.unknown), (0, 1, 0), "{hidden}");
        assert_eq!(all.error.as_ref().unwrap().number, Some(5));
        // The owner that is known counts all the same.
        assert_eq!(owners(&all), [(SHELL.pid, false)]);
        assert!(!all.heard());
        all.add(SHELL, sessions(), || Ok(processes()));
        assert_eq!(owners(&all), [(SHELL.pid, false), (12, true)]);
        assert!(all.looks == 1 && all.heard());
    }
    // A program of somebody else stays one.
    let mut all = Seen::default();
    all.add(SHELL, Ok(vec![session(30, true)]), || {
        let mut list = processes();
        list.last_mut().unwrap().start = unread;
        Ok(list)
    });
    assert_eq!((all.looks, owners(&all)), (1, vec![]));
}

#[test]
fn a_watch_hears_a_session_that_becomes_active_after_its_first_look() {
    // Each look waits for its sessions; without a sender it finds none at once.
    let (send, sessions) = mpsc::channel::<Vec<Session>>();
    send.send(vec![session(12, false), session(30, true)])
        .unwrap();
    let look = move || Ok(sessions.recv().unwrap_or_default());
    let watch = Watch::with(SHELL, look, || Ok(processes())).unwrap();
    assert!(!watch.heard());
    send.send(vec![session(12, true)]).unwrap();
    let wait = Deadline::after("watch", "an active session", Duration::from_secs(10));
    while !watch.heard() {
        wait.pause().unwrap_or_else(|error| panic!("{error}"));
    }
    drop(send);
    let seen = watch.finish().unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(owners(&seen), [(12, true)]);
    assert!(seen.looks >= 2 && seen.failed == 0);
}
