// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};
use utai_drill_kit::{
    Check, Status,
    desktop::{self, Placement, Window},
    stacked::{self, Answer, Attempt, Evidence, ROUNDS, Reading, Reply, Round, WindowResult},
};
use utai_harness::{HANG, logs::Line};

const MAIN: &str = "65930";
const W2: &str = "131468";
const MEASURED: &str = "offset -1234, round trip 312 us";
/// The clock of a page loaded after the loss: a new document has a new time origin, so the offset differs.
const RELOADED: &str = "offset 48210, round trip 298 us";
/// The reading time of the made-up reads.
const LIMIT: Duration = Duration::from_millis(500);

/// Reads w2, then main, by a made-up clock on which each reply takes 100 ms. So both get their first read within `LIMIT`,
/// however busy the machine is.
fn read_windows(
    before: &[WindowResult],
    mut read: impl FnMut(&str, &str) -> Reply,
) -> stacked::Reads {
    let now = Cell::new(Duration::ZERO);
    stacked::read_windows_by(
        || now.get(),
        &[("w2", W2), ("main", MAIN)],
        before,
        LIMIT,
        |handle, control| {
            now.set(now.get() + Duration::from_millis(100));
            read(handle, control)
        },
    )
}

fn text(id: &str) -> &'static str {
    if id == "main" {
        "main main {}"
    } else {
        "w2 slice {\"from\":\"main\"}"
    }
}
/// The driver's answer to a read that found its text.
fn found(text: &str) -> Reply {
    Reply::Answered(json!({"id":7,"ok":true,"data":{"text":text}}))
}
/// The driver's answer to a read whose control it did not find within the command limit.
fn timeout() -> Reply {
    Reply::Answered(
        json!({"id":8,"ok":false,"code":"timeout","step":"AutomationElement.FindFirst control","hresult":0}),
    )
}
/// What `Driver::request` gives when no answer came within the command limit and the driver's margin: an error,
/// with the driver lost.
fn lost() -> Reply {
    Reply::of(
        Err(utai_harness::Deadline::after(
            "page driver",
            "matching command answer",
            Duration::from_secs(14),
        )
        .fail("page driver lost: no answer within command limit plus ten seconds")),
        true,
    )
}
/// A page that runs and talks to main.
fn running(id: &str, control: &str) -> Reply {
    found(if control == "sync" {
        MEASURED
    } else {
        text(id)
    })
}
/// Reads w2, then main, through made-up driver answers; `main` answers main's reads.
fn read(
    main: impl Fn(&str) -> Reply,
    w2: impl Fn(&str) -> Reply,
) -> (Vec<WindowResult>, Vec<(String, String)>) {
    let calls = RefCell::new(Vec::new());
    let reads = read_windows(&[], |handle, control| {
        calls
            .borrow_mut()
            .push((handle.to_string(), control.to_string()));
        if handle == MAIN {
            main(control)
        } else {
            w2(control)
        }
    });
    if let Some(error) = reads.error {
        panic!("{error}");
    }
    (reads.windows, calls.into_inner())
}
/// The reads of each window as (id, result, attempts).
fn readings(reads: &[WindowResult]) -> Vec<(&str, Reading, usize)> {
    reads
        .iter()
        .map(|window| (window.id.as_str(), window.reading, window.attempts))
        .collect()
}
fn both_read() -> Vec<WindowResult> {
    read(
        |control| running("main", control),
        |control| running("w2", control),
    )
    .0
}
/// A shell B loss line as the shell writes it.
fn loss(window: &str, millis: u32, number: usize) -> Line {
    Line {
        file: "shell.0a1b2c3d.0.jsonl".into(),
        number,
        value: json!({"t":format!("2026-01-01T00:00:01.{millis:03}+00:00"),"lvl":"warn","role":"shell","evt":"shell.rendererGone","f":{"windowId":window,"kind":"renderProcessExited","reason":"terminated","exitCode":"0x00000001","action":"reload"}}),
    }
}
fn placed() -> Placement {
    Placement {
        moved: true,
        lower: Some([104, 104, 1400, 943]),
        upper: Some([104, 104, 1400, 943]),
        upper_above: Some(true),
        failed: None,
    }
}
fn evidence(round: Round, gap: u32, reads: Vec<WindowResult>) -> Evidence {
    Evidence {
        placed: Some(Ok(placed())),
        before: both_read(),
        renderers: Some(Ok(2)),
        rechecked: Some(Placement {
            moved: false,
            ..placed()
        }),
        losses: Some(vec![
            loss(round.first, 100, 40),
            loss(round.second(), 100 + gap, 41),
        ]),
        reads,
    }
}
fn results(checks: &[Check]) -> Vec<(&'static str, Status, String)> {
    checks
        .iter()
        .map(|check| {
            (
                check.code,
                check.status,
                check.numbers["window"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}
fn not_passed(checks: &[Check]) -> Vec<(&'static str, Status, String)> {
    results(checks)
        .into_iter()
        .filter(|(_, status, _)| *status != Status::Pass)
        .collect()
}

#[test]
fn every_window_read_passes_in_every_round() {
    for round in ROUNDS {
        let checks = stacked::judge(round, &evidence(round, 12, both_read()));
        assert_eq!(
            results(&checks)
                .iter()
                .map(|(code, status, _)| (*code, *status))
                .collect::<Vec<_>>(),
            [
                ("STACKED_PLACE", Status::Pass),
                ("STACKED_BEFORE", Status::Pass),
                ("STACKED_BEFORE", Status::Pass),
                ("STACKED_RENDERERS", Status::Pass),
                ("STACKED_PLACE", Status::Pass),
                ("STACKED_ORDER", Status::Pass),
                ("STACKED_GAP", Status::Pass),
                ("STACKED_READ", Status::Pass),
                ("STACKED_READ", Status::Pass),
            ]
        );
        assert_eq!(stacked::round_exit(&checks), 0);
        for check in &checks {
            assert_eq!(check.numbers["round"], round.number);
            assert_eq!(check.numbers["order"], json!([round.first, round.second()]));
            assert_eq!(check.numbers["askedWaitMs"], round.wait_ms);
            assert!(check.numbers["window"].is_string());
        }
    }
}

#[test]
fn a_window_that_stays_empty_fails() {
    let (reads, _) = read(|_| timeout(), |control| running("w2", control));
    assert_eq!(reads[1].reading, Reading::Empty);
    assert_eq!(
        reads[1].last,
        json!({"control":"sync","ok":false,"code":"timeout","step":"AutomationElement.FindFirst control"})
    );
    let round = ROUNDS[0];
    let checks = stacked::judge(round, &evidence(round, 12, reads));
    assert_eq!(
        not_passed(&checks),
        [("STACKED_READ", Status::Finding, "main".into())]
    );
    assert!(checks.last().unwrap().detail.contains("main gave empty"));
    assert_eq!(stacked::round_exit(&checks), 1);
}

#[test]
fn no_answer_fails_and_is_reported_apart_from_empty() {
    // The covered window's read goes unanswered: w2 keeps its result, main has none.
    let (reads, calls) = read(|_| lost(), |control| running("w2", control));
    assert_eq!(
        reads
            .iter()
            .map(|window| (window.id.as_str(), window.reading))
            .collect::<Vec<_>>(),
        [("w2", Reading::Read), ("main", Reading::NoAnswer)]
    );
    assert_eq!(
        calls.last().unwrap(),
        &(MAIN.to_string(), "sync".to_string())
    );
    assert_eq!(reads[1].json()["result"], "noAnswer");
    let round = ROUNDS[1];
    let checks = stacked::judge(round, &evidence(round, 12, reads));
    assert_eq!(
        not_passed(&checks),
        [("STACKED_READ", Status::Finding, "main".into())]
    );
    let detail = &checks.last().unwrap().detail;
    assert!(detail.contains("main gave noAnswer") && !detail.contains("empty"));
    assert_eq!(stacked::round_exit(&checks), 1);
    // A window that is not read after the driver was lost has no answer either.
    let (reads, calls) = read(|control| running("main", control), |_| lost());
    assert_eq!(
        reads
            .iter()
            .map(|window| window.reading)
            .collect::<Vec<_>>(),
        [Reading::NoAnswer, Reading::NoAnswer]
    );
    assert_eq!(
        reads[1].last,
        json!({"control":null,"lost":"not read: the driver was lost before"})
    );
    assert!(calls.iter().all(|(handle, _)| handle == W2));
}

#[test]
fn an_error_that_does_not_lose_the_driver_stops_the_reads_and_blames_no_window() {
    // The round's deadline ran out before a read was sent (`Driver::raw_inner` checks it first): the driver is not
    // lost, so this is an error of the step, not an answer of a window.
    let expired = || {
        utai_harness::Deadline::after(
            "stacked round",
            "both windows readable after close renderer losses",
            Duration::ZERO,
        )
        .check()
        .unwrap_err()
    };
    assert!(matches!(Reply::of(Err(expired()), false), Reply::Failed(_)));
    assert!(matches!(Reply::of(Err(expired()), true), Reply::Lost(_)));
    let calls = RefCell::new(Vec::new());
    let reads = read_windows(&[], |handle, control| {
        calls
            .borrow_mut()
            .push((handle.to_string(), control.to_string()));
        if handle == W2 {
            Reply::of(Err(expired()), false)
        } else {
            running("main", control)
        }
    });
    let error = reads
        .error
        .expect("an error that did not lose the driver stops the reads");
    assert!(error.timed_out && error.to_string().contains("deadline reached"));
    assert!(reads.windows.is_empty());
    assert_eq!(calls.into_inner(), [(W2.to_string(), "sync".to_string())]);
    // A window that had already given `read` keeps its result; the window whose read failed is not judged.
    let reads = read_windows(&[], |handle, control| {
        if handle == W2 {
            running("w2", control)
        } else {
            Reply::of(Err(expired()), false)
        }
    });
    assert!(reads.error.is_some());
    assert_eq!(readings(&reads.windows), [("w2", Reading::Read, 1)]);
}

#[test]
fn a_read_that_the_round_deadline_could_cut_short_is_not_begun() {
    // The driver's answer margin.
    let margin = Duration::from_secs(10);
    let round = |left: Duration| {
        utai_harness::Deadline::after(
            "stacked round",
            "both windows readable after close renderer losses",
            left,
        )
    };
    let begun = Cell::new(0);
    let read = || {
        begun.set(begun.get() + 1);
        running("main", "sync")
    };
    // Less than the read's command limit and the margin left: no read, and no window to blame.
    let short = stacked::read_in_time(
        &round(stacked::READ_LIMIT + margin - Duration::from_secs(1)),
        margin,
        read,
    );
    assert_eq!(begun.get(), 0);
    let Reply::Failed(error) = short else {
        panic!("a read that the deadline could cut short is not begun: {short:?}");
    };
    assert!(error.to_string().contains("no read begun"));
    // Enough time left: the read is begun.
    let long = stacked::read_in_time(&round(stacked::READ_LIMIT + margin + HANG), margin, read);
    assert_eq!(begun.get(), 1);
    assert!(matches!(long, Reply::Answered(_)));
}

#[test]
fn a_window_whose_turn_comes_after_the_reading_time_is_not_read() {
    // w2's read answers only after the reading time; main, which would give `read` at once, is not read any more.
    let now = Cell::new(Duration::ZERO);
    let calls = RefCell::new(Vec::new());
    let reads = stacked::read_windows_by(
        || now.get(),
        &[("w2", W2), ("main", MAIN)],
        &[],
        LIMIT,
        |handle, control| {
            calls.borrow_mut().push(handle.to_string());
            if handle == W2 {
                now.set(LIMIT);
                timeout()
            } else {
                running("main", control)
            }
        },
    );
    assert!(reads.error.is_none());
    let reads = reads.windows;
    assert_eq!(
        readings(&reads),
        [("w2", Reading::Empty, 1), ("main", Reading::Empty, 0)]
    );
    assert_eq!(
        reads[1].last,
        json!({"control":null,"notRead":"the reading time was over before its first read"})
    );
    assert_eq!(calls.into_inner(), [W2.to_string()]);
}

#[test]
fn the_reads_of_a_page_that_never_shows_its_clock_end_when_their_time_is_over() {
    let begun = Instant::now();
    let reads = stacked::read_windows(&[("main", MAIN)], &[], LIMIT, |_, _| {
        assert!(begun.elapsed() < HANG, "the reads do not end");
        timeout()
    });
    assert!(begun.elapsed() >= LIMIT);
    assert!(reads.error.is_none());
    assert_eq!(reads.windows[0].reading, Reading::Empty);
}

#[test]
fn a_page_whose_sync_stays_at_its_first_state_is_empty() {
    let (reads, calls) = read(
        |control| {
            found(if control == "sync" {
                "not measured"
            } else {
                text("main")
            })
        },
        |control| running("w2", control),
    );
    assert_eq!(reads[1].reading, Reading::Empty);
    assert_eq!(
        reads[1].last,
        json!({"control":"sync","ok":true,"text":"not measured"})
    );
    // `window` is only read after a measured clock, and w2 is read once.
    assert!(!calls.contains(&(MAIN.to_string(), "window".to_string())));
    assert_eq!(calls.iter().filter(|(handle, _)| handle == W2).count(), 2);
    // A measured clock under another window's id is no read of this window either.
    let attempt = Attempt {
        sync: Answer::Text(MEASURED.into()),
        window: Some(Answer::Text(text("w2").into())),
    };
    assert!(!attempt.reads("main", None) && attempt.reads("w2", None));
    assert_eq!(
        stacked::window_result("main", &[attempt], None, false).reading,
        Reading::Empty
    );
    let round = ROUNDS[2];
    let checks = stacked::judge(round, &evidence(round, 40, reads));
    assert_eq!(
        not_passed(&checks),
        [("STACKED_READ", Status::Finding, "main".into())]
    );
}

#[test]
fn a_window_that_shows_the_clock_read_before_the_ends_is_empty() {
    // Before the ends both windows show the first documents' clock.
    let before = both_read();
    assert_eq!(before[1].read_sync.as_deref(), Some(MEASURED));
    assert_eq!(before[1].json()["syncBefore"], Value::Null);
    // After the losses w2 has a new document; main still shows exactly the text read before, as the old page's
    // tree would.
    let calls = RefCell::new(Vec::new());
    let reads = read_windows(&before, |handle, control| {
        calls
            .borrow_mut()
            .push((handle.to_string(), control.to_string()));
        if handle == MAIN {
            running("main", control)
        } else {
            found(if control == "sync" {
                RELOADED
            } else {
                text("w2")
            })
        }
    });
    assert!(reads.error.is_none());
    let reads = reads.windows;
    assert_eq!(
        reads
            .iter()
            .map(|window| (window.id.as_str(), window.reading))
            .collect::<Vec<_>>(),
        [("w2", Reading::Read), ("main", Reading::Empty)]
    );
    assert_eq!(
        reads[0].json()["syncBefore"],
        MEASURED,
        "the clock that a read after the ends must differ from"
    );
    assert_eq!(reads[0].json()["readSync"], RELOADED);
    assert_eq!(reads[1].json()["syncBefore"], MEASURED);
    assert_eq!(reads[1].json()["readSync"], Value::Null);
    assert_eq!(
        reads[1].last,
        json!({"control":"sync","ok":true,"text":MEASURED})
    );
    // The old clock is no read, so main's `window` is not read either.
    let calls = calls.into_inner();
    assert!(!calls.contains(&(MAIN.to_string(), "window".to_string())));
    let attempt = Attempt {
        sync: Answer::Text(MEASURED.into()),
        window: Some(Answer::Text(text("main").into())),
    };
    assert!(attempt.reads("main", None) && !attempt.reads("main", Some(MEASURED)));
    assert!(attempt.reads("main", Some(RELOADED)));
    let round = ROUNDS[0];
    let checks = stacked::judge(round, &evidence(round, 12, reads));
    assert_eq!(
        not_passed(&checks),
        [("STACKED_READ", Status::Finding, "main".into())]
    );
    // The finding says why a measured clock is empty.
    let detail = &checks.last().unwrap().detail;
    assert!(
        detail.ends_with("; the clock from before the ends"),
        "{detail}"
    );
}

#[test]
fn a_window_that_shows_the_clock_read_before_the_ends_without_a_loss_line_cannot_be_judged() {
    // After the ends w2 has a new document, and main still shows exactly the clock read before.
    let before = both_read();
    let reads = read_windows(&before, |handle, control| {
        if handle == MAIN {
            running("main", control)
        } else {
            found(if control == "sync" {
                RELOADED
            } else {
                text("w2")
            })
        }
    });
    assert!(reads.error.is_none());
    let reads = reads.windows;
    assert_eq!(
        readings(&reads)
            .iter()
            .map(|(id, reading, _)| (*id, *reading))
            .collect::<Vec<_>>(),
        [("w2", Reading::Read), ("main", Reading::Empty)]
    );
    // No new loss line names main: its renderer may not have been lost, and its old page may simply still run.
    let round = ROUNDS[0];
    let mut without_main = evidence(round, 12, reads);
    without_main.losses = Some(vec![loss("w2", 100, 40)]);
    let checks = stacked::judge(round, &without_main);
    assert_eq!(
        not_passed(&checks),
        [
            ("STACKED_ORDER", Status::CouldNotJudge, "w2".into()),
            ("STACKED_GAP", Status::CouldNotJudge, "main,w2".into()),
            ("STACKED_READ", Status::CouldNotJudge, "main".into())
        ]
    );
    let detail = &checks.last().unwrap().detail;
    assert!(
        detail.contains("the clock from before the ends, and no new loss line names main"),
        "{detail}"
    );
    assert_eq!(stacked::round_exit(&checks), 4);
    // A loss line of main makes the same clock the old page's tree after the loss: the finding stands.
    let mut with_main = without_main.clone();
    with_main.losses = Some(vec![loss("main", 100, 40)]);
    let checks = stacked::judge(round, &with_main);
    assert_eq!(
        not_passed(&checks).last(),
        Some(&("STACKED_READ", Status::Finding, "main".into()))
    );
    assert_eq!(stacked::round_exit(&checks), 1);
    // Without a loss line, a window that shows no clock still fails, as any window that stays empty.
    let mut blank = without_main;
    blank.reads = read(|_| timeout(), |control| running("w2", control)).0;
    let checks = stacked::judge(round, &blank);
    assert_eq!(
        not_passed(&checks).last(),
        Some(&("STACKED_READ", Status::Finding, "main".into()))
    );
    assert!(!checks.last().unwrap().detail.contains("before the ends"));
    assert_eq!(stacked::round_exit(&checks), 1);
}

#[test]
fn a_window_that_reloads_is_read_again_until_it_gives_read() {
    // Main answers timeout, then `not measured`, then a measured clock; w2 answers timeout once, then reads. Each
    // window's `sync` reads are counted; `window` reads are not.
    let (main_reads, w2_reads) = (Cell::new(0), Cell::new(0));
    let calls = RefCell::new(Vec::new());
    let reads = stacked::read_windows(
        &[("w2", W2), ("main", MAIN)],
        &[],
        HANG,
        |handle, control| {
            calls
                .borrow_mut()
                .push((handle.to_string(), control.to_string()));
            let (id, count) = if handle == MAIN {
                ("main", &main_reads)
            } else {
                ("w2", &w2_reads)
            };
            if control == "window" {
                return found(text(id));
            }
            count.set(count.get() + 1);
            match (id, count.get()) {
                (_, 1) => timeout(),
                ("main", 2) => found("not measured"),
                _ => found(MEASURED),
            }
        },
    );
    assert!(reads.error.is_none());
    assert_eq!(
        readings(&reads.windows),
        [("w2", Reading::Read, 2), ("main", Reading::Read, 3)]
    );
    // Pass 1: both answer timeout, w2 first. Pass 2: w2 reads, main is not measured, w2 first again. Pass 3: only
    // main, which reads.
    let call = |handle: &str, control: &str| (handle.to_string(), control.to_string());
    assert_eq!(
        calls.into_inner(),
        [
            call(W2, "sync"),
            call(MAIN, "sync"),
            call(W2, "sync"),
            call(W2, "window"),
            call(MAIN, "sync"),
            call(MAIN, "sync"),
            call(MAIN, "window"),
        ]
    );
}

#[test]
fn only_new_losses_of_a_window_renderer_count() {
    let line = |number: usize, fields: Value| Line {
        file: "shell.0a1b2c3d.0.jsonl".into(),
        number,
        value: json!({"t":"2026-01-01T00:00:01.050+00:00","lvl":"warn","role":"shell","evt":"shell.rendererGone","f":fields}),
    };
    let unresponsive = |window: &str, number| {
        line(
            number,
            json!({"windowId":window,"kind":"renderProcessUnresponsive","reason":"unresponsive","action":"none"}),
        )
    };
    let lines = [
        // Before the ends: one loss of main's renderer and an unresponsive w2.
        loss("main", 20, 30),
        unresponsive("w2", 31),
        // After them: two real losses with an unresponsive renderer and a lost GPU helper between them.
        loss("main", 100, 40),
        unresponsive("main", 41),
        line(
            42,
            json!({"windowId":"","kind":"gpuProcessExited","reason":"crashed","exitCode":"0x00000001","action":"none","serviceName":"viz.mojom.VizMain"}),
        ),
        unresponsive("w2", 43),
        loss("w2", 112, 44),
    ];
    let baseline = stacked::renderer_losses(&lines[..2]).len();
    assert_eq!(baseline, 1);
    let new = stacked::new_losses(&lines, baseline);
    assert_eq!(
        new.iter().map(|line| line.number).collect::<Vec<_>>(),
        [40, 44]
    );
    assert_eq!(
        stacked::logged(&new),
        (vec!["main".to_string(), "w2".to_string()], Some(12))
    );
}

#[test]
fn only_the_losses_of_windows_whose_end_was_attempted_are_the_round_own() {
    let replaced = |view: &str, number| Line {
        file: "shell.0a1b2c3d.0.jsonl".into(),
        number,
        value: json!({"t":"2026-01-01T00:00:01.400+00:00","lvl":"info","role":"shell","evt":"page.replaced","f":{"view":view,"stats":{"sinceQpc":1,"byMethod":{}}}}),
    };
    let lines = [
        loss("main", 100, 40),
        loss("w2", 112, 41),
        replaced("main:1", 42),
        replaced("w2:1", 43),
        loss("main", 900, 44),
    ];
    let kept = |attempted: &[&str]| {
        stacked::without_own_losses(&lines, attempted)
            .iter()
            .map(|line| line.number)
            .collect::<Vec<_>>()
    };
    // Both ends attempted: the first loss of each window and the page it replaced are the round's own; a later loss
    // is not.
    assert_eq!(kept(&["main", "w2"]), [44]);
    // The second end was never attempted (its call or the first one failed): w2's loss is unexpected.
    assert_eq!(kept(&["main"]), [41, 43, 44]);
    // No end attempted: every line stays.
    assert_eq!(kept(&[]), [40, 41, 42, 43, 44]);
}

#[test]
fn a_gap_of_300_ms_or_more_cannot_be_judged() {
    let round = ROUNDS[3];
    let checks = stacked::judge(round, &evidence(round, 299, both_read()));
    assert!(not_passed(&checks).is_empty());
    for gap in [300, 500] {
        let checks = stacked::judge(round, &evidence(round, gap, both_read()));
        assert_eq!(
            not_passed(&checks),
            [("STACKED_GAP", Status::CouldNotJudge, "main,w2".into())]
        );
        assert_eq!(stacked::round_exit(&checks), 4);
    }
}

#[test]
fn ends_sent_at_once_may_be_logged_in_either_order() {
    for (round, logged_first) in [(ROUNDS[0], ROUNDS[1]), (ROUNDS[1], ROUNDS[0])] {
        assert_eq!(round.wait_ms, 0);
        let mut evidence = evidence(round, 1, both_read());
        evidence.losses = Some(vec![
            loss(logged_first.first, 100, 40),
            loss(logged_first.second(), 101, 41),
        ]);
        let checks = stacked::judge(round, &evidence);
        assert_eq!(not_passed(&checks), []);
        let order = checks
            .iter()
            .find(|check| check.code == "STACKED_ORDER")
            .unwrap();
        assert_eq!(order.numbers["window"], logged_first.first);
        assert!(
            order.detail.contains("the ends were sent at once"),
            "{}",
            order.detail
        );
        assert_eq!(stacked::round_exit(&checks), 0);
    }
}

#[test]
fn a_first_loss_line_of_the_wrong_window_cannot_be_judged() {
    for (round, logged_first) in [(ROUNDS[2], ROUNDS[3]), (ROUNDS[3], ROUNDS[2])] {
        assert_eq!(round.wait_ms, 50);
        let mut evidence = evidence(round, 12, both_read());
        evidence.losses = Some(vec![
            loss(logged_first.first, 100, 40),
            loss(logged_first.second(), 112, 41),
        ]);
        let checks = stacked::judge(round, &evidence);
        assert_eq!(
            not_passed(&checks),
            [(
                "STACKED_ORDER",
                Status::CouldNotJudge,
                logged_first.first.into()
            )]
        );
        assert_eq!(stacked::round_exit(&checks), 4);
    }
    // One loss line only: neither the order nor the gap is known.
    let round = ROUNDS[0];
    let mut evidence = evidence(round, 12, both_read());
    evidence.losses = Some(vec![loss("main", 100, 40)]);
    assert_eq!(
        not_passed(&stacked::judge(round, &evidence)),
        [
            ("STACKED_ORDER", Status::CouldNotJudge, "main".into()),
            ("STACKED_GAP", Status::CouldNotJudge, "main,w2".into())
        ]
    );
}

#[test]
fn three_renderers_cannot_be_judged() {
    let round = ROUNDS[0];
    for renderers in [
        Ok(3),
        Ok(1),
        Err("engine process: GetProcessTimes: OS 5".to_string()),
    ] {
        let mut evidence = evidence(round, 12, Vec::new());
        evidence.renderers = Some(renderers);
        evidence.rechecked = None;
        evidence.losses = None;
        let checks = stacked::judge(round, &evidence);
        assert_eq!(
            not_passed(&checks),
            [("STACKED_RENDERERS", Status::CouldNotJudge, "main,w2".into())]
        );
        assert!(checks.iter().all(|check| check.code != "STACKED_READ"));
        assert_eq!(stacked::round_exit(&checks), 4);
    }
}

#[test]
fn a_placement_that_did_not_hold_cannot_be_judged() {
    let shifted = Placement {
        upper: Some([104, 104, 1400, 944]),
        ..placed()
    };
    let below = Placement {
        upper_above: Some(false),
        ..placed()
    };
    let refused = Placement {
        lower: None,
        upper: None,
        upper_above: None,
        failed: Some(("SetWindowPos", 5)),
        ..placed()
    };
    let empty = Placement {
        lower: Some([0, 0, 0, 0]),
        upper: Some([0, 0, 0, 0]),
        ..placed()
    };
    assert!(placed().problem().is_none());
    assert!(
        refused
            .problem()
            .is_some_and(|problem| problem == "SetWindowPos: Win32 5")
    );
    assert_eq!(refused.json()["errorNumber"], 5);
    let round = ROUNDS[0];
    for placement in [shifted.clone(), below.clone(), refused.clone(), empty] {
        let mut evidence = evidence(round, 12, both_read());
        evidence.placed = Some(Ok(placement));
        let checks = stacked::judge(round, &evidence);
        assert_eq!(
            results(&checks),
            [("STACKED_PLACE", Status::CouldNotJudge, "w2".into())]
        );
        assert_eq!(stacked::round_exit(&checks), 4);
    }
    let mut unknown = evidence(round, 12, both_read());
    unknown.placed = Some(Err("the listed shell windows are not the driver's".into()));
    assert_eq!(
        results(&stacked::judge(round, &unknown)),
        [("STACKED_PLACE", Status::CouldNotJudge, "w2".into())]
    );
    // Checked again immediately before the first end.
    for placement in [shifted, below, refused] {
        let mut evidence = evidence(round, 12, Vec::new());
        evidence.rechecked = Some(placement);
        evidence.losses = None;
        let checks = stacked::judge(round, &evidence);
        assert_eq!(
            not_passed(&checks),
            [("STACKED_PLACE", Status::CouldNotJudge, "w2".into())]
        );
        let last = checks.last().unwrap();
        assert_eq!(last.code, "STACKED_PLACE");
        assert_eq!(last.numbers["stage"], stacked::BEFORE_ENDS);
    }
}

#[test]
fn a_placement_thread_without_a_result_is_told_from_a_late_one() {
    let late = desktop::placement_received(Err(RecvTimeoutError::Timeout), true);
    assert_eq!(late.failed, Some(("placement thread result", 1460)));
    assert_eq!(
        late.problem().as_deref(),
        Some("placement thread result: Win32 1460")
    );
    assert_eq!(late.json()["errorNumber"], 1460);
    // A thread that panicked ended without a result: its own failure, with no error number.
    let ended = desktop::placement_received(Err(RecvTimeoutError::Disconnected), false);
    assert_eq!(
        ended.failed,
        Some(("placement thread ended without a result", 0))
    );
    assert_eq!(
        ended.problem().as_deref(),
        Some("placement thread ended without a result")
    );
    assert_eq!(ended.json()["errorNumber"], Value::Null);
    assert!(!ended.moved);
    assert_eq!(desktop::placement_received(Ok(placed()), true), placed());
}

#[test]
fn a_window_that_did_not_read_before_the_ends_cannot_be_judged() {
    let round = ROUNDS[0];
    let mut evidence = evidence(round, 12, Vec::new());
    evidence.before = read(|_| timeout(), |control| running("w2", control)).0;
    evidence.renderers = None;
    evidence.rechecked = None;
    evidence.losses = None;
    let checks = stacked::judge(round, &evidence);
    assert_eq!(
        not_passed(&checks),
        [("STACKED_BEFORE", Status::CouldNotJudge, "main".into())]
    );
    assert_eq!(stacked::round_exit(&checks), 4);
}

#[test]
fn a_read_failure_with_a_large_gap_or_a_wrong_order_still_fails() {
    let round = ROUNDS[2];
    let (reads, _) = read(|_| timeout(), |control| running("w2", control));
    let mut evidence = evidence(round, 500, reads);
    let checks = stacked::judge(round, &evidence);
    assert_eq!(
        not_passed(&checks),
        [
            ("STACKED_GAP", Status::CouldNotJudge, "main,w2".into()),
            ("STACKED_READ", Status::Finding, "main".into())
        ]
    );
    assert_eq!(stacked::round_exit(&checks), 1);
    evidence.losses = Some(vec![loss("w2", 100, 40), loss("main", 900, 41)]);
    let checks = stacked::judge(round, &evidence);
    assert_eq!(
        not_passed(&checks)
            .iter()
            .map(|(code, status, _)| (*code, *status))
            .collect::<Vec<_>>(),
        [
            ("STACKED_ORDER", Status::CouldNotJudge),
            ("STACKED_GAP", Status::CouldNotJudge),
            ("STACKED_READ", Status::Finding)
        ]
    );
    assert_eq!(stacked::round_exit(&checks), 1);
}

#[test]
fn stdout_names_the_round_the_order_and_the_window_of_each_check() {
    let lines = |round: Round, evidence: &Evidence| {
        stacked::judge(round, evidence)
            .iter()
            .map(|check| utai_drill_kit::check_line(&stacked::check_json(round, check)))
            .collect::<Vec<_>>()
    };
    let (reads, _) = read(|_| timeout(), |control| running("w2", control));
    let round = ROUNDS[0];
    assert_eq!(
        lines(round, &evidence(round, 12, reads.clone())),
        [
            "pass STACKED_PLACE round 1 order main,w2 wait 0 ms window w2",
            "pass STACKED_BEFORE round 1 order main,w2 wait 0 ms window w2",
            "pass STACKED_BEFORE round 1 order main,w2 wait 0 ms window main",
            "pass STACKED_RENDERERS round 1 order main,w2 wait 0 ms window main,w2",
            "pass STACKED_PLACE round 1 order main,w2 wait 0 ms window w2 before the ends",
            "pass STACKED_ORDER round 1 order main,w2 wait 0 ms window main",
            "pass STACKED_GAP round 1 order main,w2 wait 0 ms window main,w2",
            "pass STACKED_READ round 1 order main,w2 wait 0 ms window w2",
            "finding STACKED_READ round 1 order main,w2 wait 0 ms window main",
        ]
    );
    // The red control's expected line of round 3, and a gap that cannot be judged.
    let round = ROUNDS[2];
    let lines = lines(round, &evidence(round, 300, reads));
    assert!(
        lines.contains(&"finding STACKED_READ round 3 order main,w2 wait 50 ms window main".into())
    );
    assert!(lines.contains(
        &"could not judge STACKED_GAP round 3 order main,w2 wait 50 ms window main,w2".into()
    ));
    // Rounds that were not run, and a check of another case, which has no place.
    let skipped = stacked::skipped(ROUNDS[1], "round 1 could not begin");
    assert_eq!(skipped["exitCode"], 4);
    assert_eq!(
        utai_drill_kit::check_line(&skipped["checks"][0]),
        "could not judge STACKED_SKIPPED round 2 order w2,main wait 0 ms window main,w2"
    );
    let not_begun = stacked::not_begun(ROUNDS[3], "could not begin");
    assert_eq!(not_begun["exitCode"], 3);
    assert_eq!(
        utai_drill_kit::check_line(&not_begun["checks"][0]),
        "could not judge COULD_NOT_BEGIN round 4 order w2,main wait 50 ms"
    );
    assert_eq!(
        utai_drill_kit::check_line(&json!({"result":"pass","code":"END_JUDGED"})),
        "pass END_JUDGED"
    );
}

#[test]
fn the_case_fails_with_a_failed_round_and_otherwise_cannot_be_judged() {
    assert_eq!(stacked::case_exit(&[0, 0, 0, 0]), 0);
    assert_eq!(stacked::case_exit(&[0, 4, 0, 0]), 4);
    assert_eq!(stacked::case_exit(&[4, 1, 4, 4]), 1);
    assert_eq!(stacked::case_exit(&[0, 3, 4, 4]), 3);
    assert_eq!(stacked::case_exit(&[3, 1, 4, 4]), 1);
}

#[test]
fn the_logged_order_and_gap_come_from_the_new_loss_lines() {
    let (order, gap) = stacked::logged(&[
        loss("w2", 120, 40),
        loss("w2", 130, 41),
        loss("main", 287, 42),
    ]);
    assert_eq!(order, ["w2", "w2", "main"]);
    assert_eq!(gap, Some(167));
    assert_eq!(stacked::logged(&[]), (Vec::<String>::new(), None));
}

#[test]
fn the_desktop_list_and_the_driver_handles_tell_main_from_w2() {
    let window = |pid, title: &str, visible| Window {
        desktop: "utai-drill-run".into(),
        class: "Chrome_WidgetWin_1".into(),
        title: title.into(),
        pid,
        visible,
    };
    let windows = [
        window(40, "UtaiEditor", true),
        window(40, "", false),
        window(40, "UtaiEditor", true),
        window(41, "UtaiEditor", true),
    ];
    let handles = [131_468, 7, 65_930, 9];
    assert_eq!(
        stacked::top_level(&windows, &handles, 40, MAIN, W2),
        Ok([65_930, 131_468])
    );
    // Only the low 32 bits of a window handle are significant.
    assert_eq!(
        stacked::top_level(&windows, &[0x1_0002_018c, 7, 65_930, 9], 40, MAIN, "131468"),
        Ok([65_930, 0x1_0002_018c])
    );
    // A handle with bit 31 set: the desktop list holds it sign-extended, and the driver prints UI Automation's 32-bit
    // value as a negative decimal.
    let high = 0xFFFF_FFFF_8000_418C_u64 as isize;
    assert_eq!(high, -2_147_466_868);
    assert_eq!(
        stacked::top_level(&windows, &[131_468, 7, high, 9], 40, "-2147466868", W2),
        Ok([high, 131_468])
    );
    assert!(stacked::top_level(&windows, &handles, 40, MAIN, "12345").is_err());
    assert!(stacked::top_level(&windows, &handles, 40, MAIN, MAIN).is_err());
    assert_eq!(
        stacked::top_level(&windows[..2], &handles[..2], 40, MAIN, W2),
        Err("the hidden desktop lists 1 visible shell windows titled UtaiEditor, not two".into())
    );
    // A list whose handles do not match its windows is named as such.
    assert_eq!(
        stacked::top_level(&windows, &handles[..3], 40, MAIN, W2),
        Err("the hidden desktop's window list has 4 windows but 3 handles".into())
    );
}
