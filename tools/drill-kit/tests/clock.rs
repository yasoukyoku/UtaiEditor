// SPDX-License-Identifier: GPL-3.0-or-later
//! The judges of the clock cases with made-up readings; no window and no process.
#![cfg(windows)]
use serde_json::{Value, json};
use utai_drill_kit::{
    Check, Status,
    clock::{
        judge::{
            self, Advance, Evidence, Gate, Kept, Look, NoMapping, PageId, Playhead, Reading, Sight,
            Source, Span, Stress, Writing,
        },
        page::{self, Answer, Read, Tally},
        writer::Course,
    },
    finding_lines,
    shell_layout::ShellKind::{self, Electron, Tauri},
};
use utai_harness::{finding::Finding, logs::Line};

fn page(window: &str, engine: u32, load: u32) -> PageId {
    PageId {
        window: window.into(),
        engine,
        load,
    }
}
/// The codes that are not a pass, with their status.
fn bad(checks: &[Check]) -> Vec<(&'static str, Status)> {
    checks
        .iter()
        .filter(|check| check.status != Status::Pass)
        .map(|check| (check.code, check.status))
        .collect()
}

#[test]
fn the_texts_of_the_page_are_read_strictly() {
    assert_eq!(page::answer("none").unwrap(), Answer::None);
    assert_eq!(page::answer("2: waiting").unwrap(), Answer::Waiting(2));
    assert_eq!(
        page::answer("1: released 256 bytes").unwrap(),
        Answer::Given(1, "released 256 bytes".into())
    );
    let refused = "3: failed: IPC_METHOD_NOT_FOUND: no such method";
    assert_eq!(
        page::answer(refused).unwrap(),
        Answer::Failed(3, "IPC_METHOD_NOT_FOUND: no such method".into())
    );
    assert_eq!(page::answer(refused).unwrap().press(), 3);
    for wrong in ["", "1", "0: read", "x: read", "1: ", "waiting"] {
        assert!(page::answer(wrong).is_err(), "{wrong}");
    }

    let counts =
        "attempts 9, accepted 5, different 4, badSequence 3, badChecksum 1, badOther 0, misfits 2";
    let tally = Tally {
        attempts: 9,
        accepted: 5,
        different: 4,
        bad_sequence: 3,
        bad_checksum: 1,
        bad_other: 0,
        misfits: 2,
    };
    assert_eq!(page::tally(counts).unwrap(), tally);
    assert!(page::tally(&counts.replace("misfits", "others")).is_err());
    assert!(page::tally(&format!("{counts}, more 1")).is_err());
    assert!(page::tally(&counts.replace(" 9", " -9")).is_err());

    let read = "anchorTimelineFrame 48000, anchorQpc 20000000, qpcFrequency 10000000, rate 48000, \
                counter 20100000.5, playhead 48480.0024, roundTripUs 300";
    let given = |text: String| page::read(&Answer::Given(1, text));
    let read_back = given(read.into()).unwrap().unwrap();
    assert_eq!(
        (read_back.counter, read_back.playhead),
        (20_100_000.5, 48480.0024)
    );
    assert_eq!(read_back.round_trip_us, 300.0);
    assert!(given(read.replace("48480.0024", "NaN")).is_err());
    // Only the page without a record is an answer, not another error.
    let failed = |error: &str| page::read(&Answer::Failed(1, error.into()));
    assert_eq!(failed("Error: there is no record").unwrap(), None);
    assert!(failed("Error: the clock mapping is not measured").is_err());
    assert!(page::read(&Answer::None).is_err());
    assert_eq!(page::age("1234 ms").unwrap(), 1_234);
    assert!(page::age("1234").is_err() && page::age("-1 ms").is_err());

    assert_eq!(page::last("none").unwrap(), None);
    assert_eq!(page::last("sequence 7, epoch 2").unwrap(), Some((7, 2)));
    assert!(page::last("sequence 7").is_err());
    let mapping = r#"{"handle":"1234","writerPid":77}"#;
    assert_eq!(page::mapping(mapping).unwrap(), ("1234".into(), 77));
    assert!(page::mapping(r#"{"handle":"no","writerPid":77}"#).is_err());
}

#[test]
fn the_number_of_an_engine_comes_from_the_log_of_the_shell() {
    let line = |event: &str, fields: Value| Line {
        file: "shell.jsonl".into(),
        number: 1,
        value: json!({"role":"shell","evt":event,"f":fields}),
    };
    let mut lines = vec![line("shell.engineBusy", json!({"attempt":1}))];
    assert_eq!(judge::engine(&lines), None);
    // The first two tries met the engine of the run before.
    lines.push(line("window.opened", json!({"window":"main","engine":3})));
    lines.push(line("clock.posted", json!({"view":"main:3","engine":3})));
    assert_eq!(judge::engine(&lines), Some(3));
    lines.push(line("window.opened", json!({"window":"main","engine":4})));
    assert_eq!(judge::engine(&lines), Some(4));
    // Shell B.
    lines.push(line("window.opened", json!({"window":"main"})));
    assert_eq!(judge::engine(&lines), Some(1));
}

#[test]
fn a_page_that_was_hidden_at_any_time_goes_before_every_other_verdict() {
    let sight = |page, state: &str, changes| Sight {
        page,
        state: state.into(),
        changes,
    };
    let main = || page("main", 1, 1);
    let visible = [
        sight(main(), "visible", 0),
        // Another page has a count of its own, and it may have been hidden while its window opened.
        sight(page("w2", 1, 1), "visible", 1),
        sight(main(), "visible", 0),
        sight(page("w2", 1, 1), "visible", 1),
    ];
    let gate = |sights: &[Sight]| {
        let Gate { check, closed } = judge::visible(sights);
        assert_eq!(check.code, "CLOCK_VISIBLE");
        (check.status, closed)
    };
    assert_eq!(gate(&visible), (Status::Pass, false));
    let hidden_now = [
        sight(main(), "visible", 0),
        sight(page("w2", 1, 1), "hidden", 0),
    ];
    // Hidden and visible again between two looks.
    let hidden_between = [sight(main(), "visible", 0), sight(main(), "visible", 2)];
    for sights in [&hidden_now[..], &hidden_between] {
        assert_eq!(gate(sights), (Status::CouldNotJudge, true));
    }
    // The steps failed before the first look, and that must show.
    assert_eq!(gate(&[]), (Status::CouldNotJudge, false));
}

#[test]
fn only_a_closed_gate_withholds_what_was_found() {
    let gate = |status, closed| Gate {
        check: Check::new("CLOCK_VISIBLE", status, ""),
        closed,
    };
    let checks = |status| vec![Check::new("CLOCK_COPY", status, "wrong")];
    let step = || vec![Finding::new("STEP_FAILED", "a step")];
    let codes = |checks: &[Check]| checks.iter().map(|check| check.code).collect::<Vec<_>>();
    let found = |findings: &[Finding]| {
        let codes = findings.iter().map(|finding| finding.code.clone());
        codes.collect::<Vec<_>>()
    };
    let (open, unanswered) = (
        || gate(Status::Pass, false),
        || gate(Status::CouldNotJudge, false),
    );

    let said = judge::say(vec![open()], checks(Status::Pass), vec![]);
    assert_eq!((said.exit_code, said.withheld.is_some()), (0, false));
    assert_eq!(codes(&said.checks), ["CLOCK_VISIBLE", "CLOCK_COPY"]);
    let said = judge::say(vec![open()], checks(Status::Finding), vec![]);
    assert_eq!(said.exit_code, 1);
    assert_eq!(found(&said.findings), ["CLOCK_COPY"]);

    // Nobody came to the answer: that alone could not be judged, and a step that failed on the way is a finding.
    let said = judge::say(vec![unanswered()], checks(Status::Pass), vec![]);
    assert_eq!((said.exit_code, said.withheld.is_some()), (4, false));
    let said = judge::say(vec![unanswered()], checks(Status::Pass), step());
    assert_eq!((said.exit_code, said.withheld.is_some()), (1, false));
    assert_eq!(found(&said.findings), ["STEP_FAILED"]);

    let gates = vec![open(), gate(Status::CouldNotJudge, true)];
    let said = judge::say(gates, checks(Status::Finding), step());
    assert_eq!((said.exit_code, said.findings.len()), (4, 0));
    assert_eq!(codes(&said.checks), ["CLOCK_VISIBLE"]);
    let (checks, findings) = said.withheld.unwrap();
    assert_eq!(codes(&checks), ["CLOCK_VISIBLE", "CLOCK_COPY"]);
    assert_eq!(found(&findings), ["STEP_FAILED", "CLOCK_COPY"]);

    let findings: Vec<_> = findings.iter().map(Finding::json).collect();
    let result = json!({"findings":[],"withheld":{"findings":findings}});
    assert_eq!(
        finding_lines(&result),
        [
            "withheld finding STEP_FAILED a step",
            "withheld finding CLOCK_COPY wrong"
        ]
    );
    let result = json!({"findings":findings});
    assert_eq!(finding_lines(&result)[0], "finding STEP_FAILED a step");
}

const GOOD: Tally = Tally {
    attempts: 2_000_000,
    accepted: 900_000,
    different: 50_000,
    bad_sequence: 1_100_000,
    bad_checksum: 0,
    bad_other: 0,
    misfits: 0,
};
/// What the page counts of messages: each one is whole.
const MESSAGES: Tally = Tally {
    attempts: 20_000,
    accepted: 20_000,
    different: 15_000,
    bad_sequence: 0,
    ..GOOD
};
fn stressed(kind: ShellKind) -> Stress {
    let mixed = |tally: Tally| Tally {
        misfits: tally.accepted,
        ..tally
    };
    if kind == Electron {
        return Stress {
            copy: Some(MESSAGES),
            mixed: Some(mixed(MESSAGES)),
            ..Stress::default()
        };
    }
    Stress {
        copy: Some(GOOD),
        mapped: Some(Ok(GOOD)),
        mixed: Some(mixed(GOOD)),
        early: Some(Ok(Tally {
            bad_checksum: 10,
            misfits: 5,
            ..GOOD
        })),
    }
}

#[test]
fn one_wrong_record_is_red_and_too_few_attempts_say_nothing() {
    for kind in [Tauri, Electron] {
        assert_eq!(bad(&judge::stress(kind, &stressed(kind))), [], "{kind:?}");
        let tally = stressed(kind).copy.unwrap();
        for wrong in [
            Tally {
                bad_checksum: 1,
                ..tally
            },
            Tally {
                misfits: 1,
                ..tally
            },
            Tally {
                bad_other: 1,
                ..tally
            },
            // A finding stays one if there was also too little of everything.
            Tally {
                attempts: 1,
                accepted: 0,
                different: 0,
                bad_checksum: 1,
                ..tally
            },
        ] {
            let evidence = Stress {
                copy: Some(wrong),
                ..stressed(kind)
            };
            let wanted = [("CLOCK_COPY", Status::Finding)];
            assert_eq!(bad(&judge::stress(kind, &evidence)), wanted, "{wrong:?}");
        }
    }
    let mapped = |tally| {
        let evidence = Stress {
            mapped: tally,
            ..stressed(Tauri)
        };
        bad(&judge::stress(Tauri, &evidence))
    };
    let wrong = Tally {
        bad_checksum: 1,
        ..GOOD
    };
    let wanted = [("CLOCK_MAPPED", Status::Finding)];
    assert_eq!(mapped(Some(Ok(wrong))), wanted);
    assert_eq!(mapped(None), [("CLOCK_MAPPED", Status::CouldNotJudge)]);
    let few = |kind, tally| {
        let evidence = Stress {
            copy: tally,
            ..stressed(kind)
        };
        bad(&judge::stress(kind, &evidence))
    };
    for tally in [
        None,
        Some(Tally {
            attempts: 999_999,
            ..GOOD
        }),
        Some(Tally {
            accepted: 19_999,
            ..GOOD
        }),
        Some(Tally {
            different: 999,
            ..GOOD
        }),
        // Nobody wrote while the page read.
        Some(Tally {
            bad_sequence: 0,
            ..GOOD
        }),
    ] {
        let wanted = [("CLOCK_COPY", Status::CouldNotJudge)];
        assert_eq!(few(Tauri, tally), wanted, "{tally:?}");
    }
    let tally = Tally {
        different: 9_999,
        ..MESSAGES
    };
    assert_eq!(
        few(Electron, Some(tally)),
        [("CLOCK_COPY", Status::CouldNotJudge)]
    );
    // A message is a copy, so its two numbers never differ.
    let tally = Tally {
        bad_sequence: 1,
        ..MESSAGES
    };
    assert_eq!(
        few(Electron, Some(tally)),
        [("CLOCK_COPY", Status::Finding)]
    );
}

#[test]
fn a_control_that_stays_green_says_that_the_count_is_worth_nothing() {
    let green = Some(GOOD);
    for kind in [Tauri, Electron] {
        let evidence = Stress {
            mixed: green,
            ..stressed(kind)
        };
        assert_eq!(
            bad(&judge::stress(kind, &evidence)),
            [("CLOCK_CONTROL_MIXED", Status::CouldNotJudge)]
        );
    }
    let early = |tally| {
        let evidence = Stress {
            early: tally,
            ..stressed(Tauri)
        };
        bad(&judge::stress(Tauri, &evidence))
    };
    let wanted = [("CLOCK_CONTROL_EARLY", Status::CouldNotJudge)];
    assert_eq!(early(None), wanted);
    // Both counts must be above 0.
    for (bad_checksum, misfits) in [(0, 0), (1, 0), (0, 1)] {
        let tally = Tally {
            bad_checksum,
            misfits,
            ..GOOD
        };
        assert_eq!(early(Some(Ok(tally))), wanted);
    }
}

#[test]
fn a_mapping_that_did_not_come_about_is_no_count_that_was_right() {
    let refused = || NoMapping::of("IPC_CONNECTION_FAILED: DuplicateHandle failed".into());
    let no_method = || NoMapping::of("IPC_METHOD_NOT_FOUND: unknown request method".into());
    assert!(matches!(refused(), NoMapping::Refused(why) if why.contains("DuplicateHandle")));
    // The shell did not ask Windows. For the first there is an advice.
    assert!(matches!(no_method(), NoMapping::Failed(why) if why.contains("ROOT")));
    for error in ["IPC_TIMEOUT: no answer", "IPC_PEER_GONE: no record", "x"] {
        assert_eq!(NoMapping::of(error.into()), NoMapping::Failed(error.into()));
    }
    let judged = |mapped, early| {
        let evidence = Stress {
            mapped: Some(mapped),
            early,
            ..stressed(Tauri)
        };
        judge::stress(Tauri, &evidence)
    };
    // An answer from Windows has a name of its own, and neither the count nor its control is there.
    let checks = judged(Err(refused()), None);
    assert_eq!(bad(&checks), []);
    let codes: Vec<_> = checks.iter().map(|check| check.code).collect();
    assert_eq!(
        codes,
        ["CLOCK_COPY", "CLOCK_MAPPING_REFUSED", "CLOCK_CONTROL_MIXED"]
    );
    assert!(checks[1].detail.contains("DuplicateHandle"));
    let could_not = |code| (code, Status::CouldNotJudge);
    let checks = judged(Err(no_method()), None);
    let both = ["CLOCK_MAPPED", "CLOCK_CONTROL_EARLY"].map(could_not);
    assert_eq!(bad(&checks), both);
    assert!(checks[1].detail.contains("ROOT"));
    // The first mapping worked and the second one did not: the count stays, whatever it found, and has no control.
    let early = could_not("CLOCK_CONTROL_EARLY");
    assert_eq!(bad(&judged(Ok(GOOD), Some(Err(refused())))), [early]);
    let wrong = Tally { misfits: 1, ..GOOD };
    assert_eq!(
        bad(&judged(Ok(wrong), Some(Err(refused())))),
        [("CLOCK_MAPPED", Status::Finding), early]
    );
}

fn look(at: i64, last: page::Last) -> Look {
    Look {
        at,
        page: page("main", 1, 1),
        source: Source::Shell,
        last,
        steps_back: 0,
    }
}
fn advance_until(to: Option<i64>, looks: &[Look]) -> (Advance, i64) {
    let span = Span { from: 1_000, to };
    judge::advance(span, 2, &looks.iter().collect::<Vec<_>>())
}
fn advance(looks: &[Look]) -> Advance {
    advance_until(None, looks).0
}

#[test]
fn a_page_must_show_newer_records_of_the_writer() {
    // The record of the writer before may still be there at first.
    let moves = [
        look(1_100, Some((9, 1))),
        look(2_100, Some((40, 2))),
        look(3_100, Some((140, 2))),
        look(3_200, Some((140, 2))),
        look(4_100, Some((240, 2))),
    ];
    assert_eq!(advance(&moves), Advance::Moves);
    assert_eq!(advance(&moves[..2]), Advance::Unseen);
    assert_eq!(advance(&[]), Advance::Unseen);

    // A window with nothing, and one with nothing but the record of the writer before.
    for last in [None, Some((9, 1))] {
        let nothing = [look(2_000, last), look(11_000, last)];
        assert_eq!(advance(&nothing), Advance::Unseen);
        let nothing = [look(2_000, last), look(11_001, last)];
        assert_eq!(advance(&nothing), Advance::Nothing);
    }

    let mut stands = moves.to_vec();
    stands.extend([5_000, 6_000, 6_100].map(|at| look(at, Some((240, 2)))));
    assert_eq!(advance(&stands[..6]), Advance::Moves);
    assert_eq!(advance(&stands), Advance::Stands);

    let mut back = moves.to_vec();
    back.push(look(5_000, Some((239, 2))));
    assert_eq!(advance(&back), Advance::Back);
    // A record of the writer before, or none at all, after one of this writer.
    for last in [Some((900, 1)), None] {
        back[5] = look(5_000, last);
        assert_eq!(advance(&back), Advance::Back);
    }
    // A step that no look has seen, but the page has.
    back[5] = Look {
        steps_back: 1,
        ..look(5_000, Some((340, 2)))
    };
    assert_eq!(advance(&back), Advance::Back);
}

#[test]
fn a_long_time_without_a_look_says_nothing_unless_something_was_wrong() {
    let (one, two) = (look(2_000, Some((100, 2))), look(3_000, Some((200, 2))));
    let moves = [one.clone(), two.clone()];
    assert_eq!(advance_until(Some(4_000), &moves), (Advance::Moves, 1_000));
    // Before the first look: when the record came, nobody knows, so it is not said that it came too late either.
    let first = [look(11_001, Some((40, 2))), look(12_000, Some((140, 2)))];
    assert_eq!(advance(&first), Advance::Unseen);
    // Between two looks, where the record may have stood still, and after the last one.
    let between = [one.clone(), look(12_001, Some((300, 2)))];
    let unseen = (Advance::Unseen, 10_001);
    assert_eq!(advance_until(Some(12_500), &between), unseen);
    assert_eq!(advance_until(Some(13_001), &moves), unseen);
    assert_eq!(
        advance_until(Some(13_000), &moves),
        (Advance::Moves, 10_000)
    );
    let stands = [one, look(12_001, Some((100, 2)))];
    assert_eq!(advance_until(None, &stands), (Advance::Stands, 10_001));
}

const COURSE: Course = Course {
    start: 50_000_000,
    frequency: 10_000_000,
    rate: 48_000,
};
/// The counter at a moment of the case.
fn counter(ms: i64) -> i64 {
    100_000_000 + ms * 10_000
}
/// A page that reads right, 20 ms after a press at `ms` whose answer took 40 ms.
fn reading(page: PageId, epoch: u32, ms: i64) -> Reading {
    let at = counter(ms + 20);
    Reading {
        page,
        epoch,
        before: counter(ms),
        after: counter(ms + 40),
        read: Some(Read {
            counter: at as f64,
            playhead: (at - COURSE.start) as f64 * 0.0048,
            round_trip_us: 1_000.0,
        }),
    }
}
/// Moves the counter of a page, and with it its playhead.
fn shift(reading: &mut Reading, by: f64) {
    let read = reading.read.as_mut().unwrap();
    read.counter += by;
    read.playhead += by * 0.0048;
}

#[test]
fn a_playhead_that_is_wrong_by_a_tenth_of_a_second_is_red() {
    let right = reading(page("main", 1, 1), 2, 5_000);
    let judged = |change: &dyn Fn(&mut Reading)| {
        let mut reading = right.clone();
        change(&mut reading);
        judge::playhead(&COURSE, &reading)
    };
    /// The page's idea of the counter, and the playhead that belongs to it.
    fn at(reading: &mut Reading, counter: f64) {
        let by = counter - reading.read.unwrap().counter;
        shift(reading, by);
    }
    fn frames(reading: &mut Reading, by: f64) {
        reading.read.as_mut().unwrap().playhead += by;
    }
    assert_eq!(judged(&|_| {}), Playhead::Right);
    assert_eq!(judged(&|reading| reading.read = None), Playhead::NoRecord);
    for by in [-1_000_000.0, 1_000_000.0] {
        // The page's idea of the counter, with the playhead that belongs to it.
        let counter = |reading: &mut Reading| shift(reading, by);
        assert_eq!(judged(&counter), Playhead::WrongCounter);
        // The playhead alone.
        let frame = |reading: &mut Reading| frames(reading, by * 0.0048);
        assert_eq!(judged(&frame), Playhead::WrongFrame);
        // Also at the edges of the widest reading that counts.
        for edge in [0, 98] {
            let wide = |reading: &mut Reading| {
                let edge = (reading.before + edge * 10_000) as f64;
                reading.after = reading.before + 980_000;
                at(reading, edge);
            };
            assert_eq!(judged(&wide), Playhead::Right);
            let shifted = |reading: &mut Reading| {
                wide(reading);
                counter(reading);
            };
            assert_eq!(judged(&shifted), Playhead::WrongCounter);
        }
    }
    // Half of the round trip is the page's own uncertainty.
    let early = |by: f64| {
        move |reading: &mut Reading| {
            let early = reading.before as f64 - by;
            at(reading, early);
        }
    };
    assert_eq!(judged(&early(4_999.0)), Playhead::Right);
    assert_eq!(judged(&early(5_001.0)), Playhead::WrongCounter);
    // One frame is allowed.
    let frames = |by| move |reading: &mut Reading| frames(reading, by);
    assert_eq!(judged(&frames(0.99)), Playhead::Right);
    assert_eq!(judged(&frames(-1.01)), Playhead::WrongFrame);
    // An answer that took so long cannot show a shift any more, but what is wrong stays wrong.
    let slow = |reading: &mut Reading| reading.after = reading.before + 1_000_000;
    assert_eq!(judged(&slow), Playhead::Slow);
    assert_eq!(
        judged(&|reading| {
            slow(reading);
            frames(100.0)(reading);
        }),
        Playhead::WrongFrame
    );
}

/// A whole run without a fault.
fn followed(kind: ShellKind, diagnostic: bool) -> (Evidence, Vec<Line>) {
    let span = |from, to| Span { from, to };
    let writer = |epoch, control, from, to| Writing {
        epoch,
        control,
        course: COURSE,
        span: span(from, Some(to)),
    };
    let writers = vec![
        writer(1, true, 1_000, 21_000),
        writer(2, false, 22_000, 60_000),
        writer(3, false, 63_000, 120_000),
    ];
    let lost = (kind == Tauri).then_some(50_000);
    let mut pages = vec![
        (page("main", 1, 1), span(0, lost)),
        (page("w2", 1, 1), span(500, Some(44_000))),
        (page("w2", 1, 2), span(45_000, lost.or(Some(70_000)))),
        (page("w3", 1, 1), span(27_000, Some(35_000))),
        (page("w3", 1, 2), span(36_000, lost)),
    ];
    if kind == Tauri {
        pages.extend([
            (page("main", 2, 1), span(51_000, None)),
            (page("w2", 2, 1), span(51_000, Some(70_000))),
            (page("w3", 2, 1), span(51_000, None)),
        ]);
    }
    let mapped = if diagnostic {
        vec![
            (2, span(30_000, Some(50_000))),
            (2, span(55_000, Some(60_000))),
        ]
    } else {
        vec![]
    };
    let mut looks = Vec::new();
    let mut readings = Vec::new();
    let has = |span: &Span, at| span.from <= at && span.to.is_none_or(|to| at <= to);
    for (page, there) in &pages {
        for writer in &writers {
            let mut ats = (0..120)
                .map(|second| second * 1_000 + 500)
                .filter(|at| has(there, *at) && has(&writer.span, *at))
                .peekable();
            if let Some(at) = ats.peek() {
                let mut reading = reading(page.clone(), writer.epoch, *at);
                if writer.control {
                    reading.read.as_mut().unwrap().playhead = -9e15;
                }
                readings.push(reading);
            }
            for at in ats {
                let number = if writer.control { 42 } else { at as u32 / 10 };
                let mut look = Look {
                    at,
                    page: page.clone(),
                    source: Source::Shell,
                    last: Some((number, writer.epoch)),
                    steps_back: 0,
                };
                looks.push(look.clone());
                let with = |(epoch, span): &(u32, Span)| *epoch == writer.epoch && has(span, at);
                if mapped.iter().any(with) {
                    look.source = Source::Mapped;
                    looks.push(look);
                }
            }
        }
    }
    let last = [Some((5_990, 2)); 2];
    let open = pages.iter().filter(|(_, span)| has(span, 61_000));
    let kept = Kept {
        epoch: 2,
        at: 61_000,
        pages: open.map(|(page, _)| (page.clone(), last, 2_000)).collect(),
    };
    let refused = |button| {
        let error = "IPC_METHOD_NOT_FOUND: no such method".into();
        (button, Answer::Failed(1, error))
    };
    let shell = |event: &str, fields: Value| Line {
        file: "shell.jsonl".into(),
        number: 1,
        value: json!({"role":"shell","evt":event,"f":fields}),
    };
    let posted = |(page, _): &(PageId, Span)| {
        // A view keeps its name when its page is loaded again.
        let view = format!("{}:{}", page.window, page.engine);
        shell("clock.posted", json!({"view":view,"engine":page.engine}))
    };
    let lines = if kind == Tauri {
        pages.iter().map(posted).collect()
    } else {
        vec![]
    };
    let evidence = Evidence {
        writers,
        mapped,
        unmapped: vec![],
        looks,
        readings,
        kept: Some(kept),
        read_only: (kind == Tauri).then(|| "0xC0000005".into()),
        shell_starts: (kind == Tauri).then_some(1),
        released: (kind == Tauri).then(|| "ArrayBuffer 0".into()),
        refusals: if diagnostic {
            vec![]
        } else {
            vec![refused("map"), refused("channel")]
        },
        pages,
    };
    (evidence, lines)
}

/// All pages are 100 ms late from their start.
fn all_late(evidence: &mut Evidence) {
    let readings = evidence.readings.iter_mut();
    readings.for_each(|reading| shift(reading, -1_000_000.0));
}
/// The windows that the first one opens never get a record.
fn popouts_without_a_record(evidence: &mut Evidence) {
    let looks = evidence.looks.iter_mut();
    let looks = looks.filter(|look| look.page.window != "main" && look.source == Source::Shell);
    looks.for_each(|look| look.last = None);
    let readings = evidence.readings.iter_mut();
    let readings = readings.filter(|reading| reading.page.window != "main");
    readings.for_each(|reading| reading.read = None);
    let kept = evidence.kept.iter_mut().flat_map(|kept| &mut kept.pages);
    let kept = kept.filter(|(page, ..)| page.window != "main");
    kept.for_each(|(_, last, _)| *last = [None, None]);
}

#[test]
fn the_control_must_be_red_for_both_verdicts_in_both_windows() {
    use Status::{CouldNotJudge, Pass};
    type Change = fn(&mut Evidence);
    let changes: [(&str, Change, (Status, bool)); 11] = [
        ("nothing", |_| {}, (Pass, false)),
        // A page with a fault of its own is red in another way. The fault must come out with the next writer, and if it does
        // not, nothing has shown that the case notices a record that stands still.
        ("every page is late", all_late, (CouldNotJudge, false)),
        (
            "no record",
            popouts_without_a_record,
            (CouldNotJudge, false),
        ),
        (
            "it moved in one window",
            |evidence| {
                let looks = evidence.looks.iter_mut();
                let looks = looks.filter(|look| look.page.window == "w2" && look.at < 21_000);
                for (number, look) in looks.enumerate() {
                    look.last = Some((number as u32, 1));
                }
            },
            (CouldNotJudge, true),
        ),
        (
            "nobody looked at one window",
            |evidence| evidence.looks.retain(|look| look.page.window != "w2"),
            (CouldNotJudge, true),
        ),
        (
            "the playhead was right in one window",
            |evidence| evidence.readings[0] = reading(page("main", 1, 1), 1, 1_500),
            (CouldNotJudge, true),
        ),
        (
            "right, but only after a long time",
            |evidence| {
                let mut slow = reading(page("main", 1, 1), 1, 1_500);
                slow.after += 10_000_000;
                evidence.readings[0] = slow;
            },
            (CouldNotJudge, true),
        ),
        (
            "one window has no playhead",
            |evidence| {
                evidence.readings.remove(0);
            },
            (CouldNotJudge, true),
        ),
        // Where the steps failed before the answer, it is they that must show.
        (
            "one window",
            |evidence| evidence.pages.truncate(1),
            (CouldNotJudge, false),
        ),
        (
            "no control",
            |evidence| {
                evidence.writers.remove(0);
            },
            (CouldNotJudge, false),
        ),
        (
            "a control that was cut short",
            |evidence| {
                evidence.writers[0].span.to = None;
                evidence.readings.clear();
            },
            (CouldNotJudge, false),
        ),
    ];
    for (name, change, wanted) in changes {
        let (mut evidence, _) = followed(Tauri, true);
        change(&mut evidence);
        let Gate { check, closed } = evidence.control();
        assert_eq!(check.code, "CLOCK_CONTROL");
        assert_eq!((check.status, closed), wanted, "{name}: {}", check.detail);
    }
}

#[test]
fn each_fault_of_a_run_is_red_under_its_own_name() {
    use Status::{CouldNotJudge, Finding};
    let runs = [(Tauri, true), (Tauri, false), (Electron, false)];
    let mut can_fail = Vec::new();
    let mut codes = Vec::new();
    for (kind, diagnostic) in runs {
        let (evidence, lines) = followed(kind, diagnostic);
        let checks = judge::course(kind, diagnostic, &evidence, &lines);
        assert_eq!(bad(&checks), [], "{kind:?} {diagnostic}: {checks:?}");
        codes.extend(checks.iter().map(|check| check.code));
    }
    /// What happened, and the checks that must say so, no more and no less.
    type Fault = (
        &'static str,
        fn(&mut Evidence, &mut Vec<Line>),
        &'static [(&'static str, Status)],
    );
    fn w3(look: &&mut Look) -> bool {
        look.page.window == "w3" && look.page.load == 2 && look.source == Source::Shell
    }
    fn kept(evidence: &mut Evidence) -> &mut Vec<(PageId, [page::Last; 2], u64)> {
        &mut evidence.kept.as_mut().unwrap().pages
    }
    let everywhere: [Fault; 14] = [
        (
            "every page is late from the start",
            |evidence, _| all_late(evidence),
            &[("CLOCK_PLAYHEAD", Finding)],
        ),
        (
            "no window but the first gets a record",
            |evidence, _| popouts_without_a_record(evidence),
            &[
                ("CLOCK_ADVANCES", Finding),
                ("CLOCK_PLAYHEAD", Finding),
                ("CLOCK_KEPT", Finding),
            ],
        ),
        (
            "nobody looked at a page for more than ten seconds",
            |evidence, _| {
                let away = |look: &Look| look.source == Source::Shell && look.at / 1_000 >= 109;
                evidence.looks.retain(|look| !away(look));
            },
            &[("CLOCK_ADVANCES", CouldNotJudge)],
        ),
        (
            "nobody asked a page for its playhead",
            |evidence, _| {
                let w3 = page("w3", 1, 2);
                evidence.readings.retain(|reading| reading.page != w3);
            },
            &[("CLOCK_PLAYHEAD", CouldNotJudge)],
        ),
        (
            "a reloaded page has nothing",
            |evidence, _| {
                let looks = evidence.looks.iter_mut().filter(w3);
                looks.for_each(|look| look.last = None);
            },
            &[("CLOCK_ADVANCES", Finding)],
        ),
        (
            "a step back that only the page saw",
            |evidence, _| {
                let mut looks = evidence.looks.iter_mut().filter(w3);
                looks.next().unwrap().steps_back = 1;
            },
            &[("CLOCK_ADVANCES", Finding)],
        ),
        (
            "the clock of a page is 100 ms late",
            |evidence, _| {
                let readings = evidence.readings.iter_mut();
                let mut readings = readings.filter(|reading| reading.epoch == 3);
                shift(readings.next().unwrap(), -1_000_000.0);
            },
            &[("CLOCK_PLAYHEAD", Finding)],
        ),
        (
            "no reading was quick enough",
            |evidence, _| {
                for reading in &mut evidence.readings {
                    reading.after += 10_000_000;
                }
            },
            &[("CLOCK_PLAYHEAD", CouldNotJudge)],
        ),
        (
            "a record came after the writer had ended",
            |evidence, _| kept(evidence)[0].1[1] = Some((5_991, 2)),
            &[("CLOCK_KEPT", Finding)],
        ),
        (
            "the pages forgot the last record",
            |evidence, _| kept(evidence)[1].1 = [None, None],
            &[("CLOCK_KEPT", Finding)],
        ),
        (
            "a page shows the last record of the writer before",
            |evidence, _| kept(evidence)[1].1 = [Some((42, 1)); 2],
            &[("CLOCK_KEPT", Finding)],
        ),
        (
            "the shell gives the last record on and on",
            |evidence, _| kept(evidence)[2].2 = 40,
            &[("CLOCK_KEPT", Finding)],
        ),
        (
            "one page was left out",
            |evidence, _| {
                kept(evidence).pop();
            },
            &[("CLOCK_KEPT", CouldNotJudge)],
        ),
        (
            "nobody looked at the last record",
            |evidence, _| evidence.kept = None,
            &[("CLOCK_KEPT", CouldNotJudge)],
        ),
    ];
    for (name, change, wanted) in everywhere {
        for (kind, diagnostic) in runs {
            let (mut evidence, mut lines) = followed(kind, diagnostic);
            change(&mut evidence, &mut lines);
            let found = bad(&judge::course(kind, diagnostic, &evidence, &lines));
            assert_eq!(found, wanted, "{name}, {kind:?} {diagnostic}");
            can_fail.extend(found.iter().map(|(code, _)| *code));
        }
    }
    let shell_a: [Fault; 12] = [
        (
            "a window without the writer's own record",
            |evidence, _| {
                let looks = evidence.looks.iter_mut();
                looks
                    .filter(|look| look.source == Source::Mapped && look.page.window == "w2")
                    .for_each(|look| look.last = Some((0, 9)));
            },
            &[("CLOCK_MAPPED", Finding)],
        ),
        (
            "the mapping was never tried",
            |evidence, _| evidence.mapped.clear(),
            &[("CLOCK_MAPPED", CouldNotJudge)],
        ),
        (
            "the second mapping did not come about, and nobody refused it",
            |evidence, _| {
                evidence.mapped.pop();
                let timeout = NoMapping::of("IPC_TIMEOUT: no answer".into());
                evidence.unmapped.push(timeout);
            },
            &[("CLOCK_MAPPED", CouldNotJudge)],
        ),
        (
            "one of the two pages of a window was not posted",
            |_, lines| {
                assert_eq!(lines.remove(2).value, lines[1].value);
            },
            &[("CLOCK_POSTED", Finding)],
        ),
        (
            "a page was given the buffer twice",
            |_, lines| lines.push(lines[0].clone()),
            &[("CLOCK_POSTED", Finding)],
        ),
        (
            "the page after the loss of the engine was not posted",
            |_, lines| {
                lines.pop();
            },
            &[("CLOCK_POSTED", Finding)],
        ),
        (
            "a call for the buffer failed",
            |_, lines| {
                let mut line = lines[0].clone();
                line.value["evt"] = json!("clock.bufferFailed");
                lines.push(line);
            },
            &[("CLOCK_BUFFER", Finding)],
        ),
        (
            "the page could write",
            |evidence, _| evidence.read_only = Some("written".into()),
            &[("CLOCK_READ_ONLY", Finding)],
        ),
        (
            "something else ended the renderer",
            |evidence, _| evidence.read_only = Some("0x00000001".into()),
            &[("CLOCK_READ_ONLY", Finding)],
        ),
        (
            "the shell was started again",
            |evidence, _| evidence.shell_starts = Some(2),
            &[("CLOCK_ENGINE_LOSS", Finding)],
        ),
        (
            "the buffer was not released",
            |evidence, _| evidence.released = Some("ArrayBuffer 256".into()),
            &[("CLOCK_RELEASE", Finding)],
        ),
        (
            "the steps ended early",
            |evidence, _| {
                evidence.read_only = None;
                evidence.shell_starts = None;
                evidence.released = None;
            },
            &[
                ("CLOCK_READ_ONLY", CouldNotJudge),
                ("CLOCK_ENGINE_LOSS", CouldNotJudge),
                ("CLOCK_RELEASE", CouldNotJudge),
            ],
        ),
    ];
    for (name, change, wanted) in shell_a {
        let (mut evidence, mut lines) = followed(Tauri, true);
        change(&mut evidence, &mut lines);
        let found = bad(&judge::course(Tauri, true, &evidence, &lines));
        assert_eq!(found, wanted, "{name}");
        can_fail.extend(found.iter().map(|(code, _)| *code));
    }
    // Where nobody may serve the diagnostic methods, an answer to one is a finding, and so is another error.
    for answer in [
        Answer::Given(1, r#"{"handle":"1","writerPid":2}"#.into()),
        Answer::Failed(1, "IPC_TIMEOUT: no answer".into()),
    ] {
        for (kind, diagnostic) in [(Tauri, false), (Electron, false)] {
            let (mut evidence, lines) = followed(kind, diagnostic);
            evidence.refusals[0].1 = answer.clone();
            let found = bad(&judge::course(kind, diagnostic, &evidence, &lines));
            assert_eq!(found, [("CLOCK_METHODS", Finding)]);
            can_fail.push("CLOCK_METHODS");
        }
    }
    codes.retain(|code| !can_fail.contains(code));
    assert!(
        codes.is_empty(),
        "nothing shows that these can fail: {codes:?}"
    );
    // A refused mapping is an answer to the question whether it works. It has a name of its own and its reason, and
    // CLOCK_MAPPED is only there if a page could show the writer's own record at some time.
    for mapped in [0, 1] {
        let (mut evidence, lines) = followed(Tauri, true);
        evidence.mapped.truncate(mapped);
        evidence.unmapped.push(NoMapping::Refused("Win32 5".into()));
        let checks = judge::course(Tauri, true, &evidence, &lines);
        assert_eq!(bad(&checks), []);
        let of = |code| checks.iter().find(|check| check.code == code);
        let refused = of("CLOCK_MAPPING_REFUSED").unwrap();
        assert!(refused.detail.contains("Win32 5"));
        assert_eq!(of("CLOCK_MAPPED").is_some(), mapped == 1);
    }
}
