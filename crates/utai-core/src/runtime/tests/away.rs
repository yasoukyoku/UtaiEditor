// SPDX-License-Identifier: GPL-3.0-or-later
//! What the windows hear while audio is away, and what becomes of their requests.
use super::{
    alone::{AUDIO_PID, Alone},
    *,
};
use TransportOp::{Pause, Play, Seek, Stop};
use TransportState::{Held, Paused, Playing, Stopped};

pub(super) const SECOND: Duration = Duration::from_secs(1);
pub(super) const NOTHING: [&str; 0] = [];
pub(super) const RESTARTING: &str = "restarting AUDIO_RESTARTING";
const DOWN: &str = "down IPC_PEER_GONE";

/// A core whose audio plays there, 900 frames after it said so last.
pub(super) fn playing_at(frame: i64) -> Alone {
    let mut core = Alone::new(&[set_format()]);
    core.links(Playing, frame - 900, 1);
    core.audio_says::<TransportPositionMethod>(&TransportPosition { epoch: 1, frame });
    core.told();
    core.asked();
    core
}
pub(super) fn stays_off() -> Value {
    let error = json!({"code":"PROC_STAYS_OFF","params":{"component":"audio"},"englishDetail":""});
    json!({ "error": error })
}
fn shutdown() -> Value {
    json!({"reason":"test","deadlineMs":3000})
}

#[test]
fn the_windows_hear_once_that_audio_is_gone_whoever_tells_core_first() {
    enum Tells {
        Link,
        Guardian,
    }
    use Tells::{Guardian, Link};
    let hears = |core: &mut Alone, tells: &Tells| match tells {
        Link => core.link_ends(),
        Guardian => core.audio_ended(json!({})),
    };
    let orders: [&[Tells]; 4] = [
        &[Link],
        &[Link, Guardian],
        &[Guardian, Link],
        &[Guardian, Guardian, Link],
    ];
    for (state, shown) in [
        (Playing, "paused at 1400"),
        (Paused, "paused at 500"),
        (Held, "paused at 500"),
        (Stopped, "stopped at 500"),
    ] {
        for (order, tells) in orders.iter().enumerate() {
            let mut core = Alone::new(&[]);
            core.links(state.clone(), 500, 1);
            let position = TransportPosition {
                epoch: 1,
                frame: 1400,
            };
            core.audio_says::<TransportPositionMethod>(&position);
            core.told();
            hears(&mut core, &tells[0]);
            assert_eq!(core.told(), [RESTARTING, shown], "{state:?} {order}");
            for later in &tells[1..] {
                hears(&mut core, later);
            }
            assert_eq!(core.told(), NOTHING, "{state:?} {order}");
            assert_eq!(core.opens_a_window(), [RESTARTING, shown]);
        }
    }
}

#[test]
fn the_end_of_another_process_is_not_the_end_of_audio() {
    let mut core = playing_at(1400);
    core.audio_ended(json!({"pid":AUDIO_PID + 1}));
    assert_eq!(core.told(), NOTHING);
    core.audio_ended(json!({"pid":AUDIO_PID + 1,"role":"shell","instance":"shell"}));
    assert_eq!(core.told(), NOTHING);
}

#[test]
fn what_audio_said_before_its_end_changes_the_place_and_never_starts_the_transport() {
    let mut core = playing_at(1400);
    core.audio_ended(json!({}));
    core.told();
    for (state, frame, shown) in [
        (Playing, 1500, "paused at 1500"),
        (Stopped, 0, "stopped at 0"),
    ] {
        let mut changed = audio::told(0, state, json!([])).unwrap().transport;
        changed.frame = frame;
        core.audio_says::<TransportStateChangedMethod>(&changed);
        assert_eq!(core.told(), [shown]);
    }

    // It takes nothing back that a user has asked for since.
    let mut core = playing_at(1400);
    core.audio_ended(json!({}));
    core.asks(Stop);
    core.told();
    let mut changed = audio::told(0, Playing, json!([])).unwrap().transport;
    changed.seq = 0;
    core.audio_says::<TransportStateChangedMethod>(&changed);
    assert_eq!(core.told(), NOTHING);
}

#[test]
fn an_answer_to_a_load_from_before_the_end_does_not_say_that_audio_runs() {
    for answer in ["good", "none"] {
        let mut core = Alone::new(&[set_format()]);
        core.links(Stopped, 0, 1);
        core.told();
        let load = core.asked().remove(0);
        assert_eq!(load.1, "load 1");
        core.audio_ended(json!({}));
        assert_eq!(core.told(), [RESTARTING, "stopped at 0"]);
        match answer {
            "good" => core.answers::<EngineLoadProjectMethod>(load.0, &Epoch { epoch: 1 }),
            _ => core.pass(11 * SECOND),
        }
        core.link_ends();
        assert_eq!(core.told(), NOTHING);
        assert_eq!(core.opens_a_window(), [RESTARTING, "stopped at 0"]);
    }
}

#[test]
fn an_audio_that_lived_on_is_heard_again_as_it_is() {
    let mut core = playing_at(1400);
    core.link_ends();
    core.told();
    core.links(Playing, 2000, 1);
    assert_eq!(core.told(), ["running", "playing at 2000"]);
    assert_eq!(core.asked_for(), ["load 1"]);
}

#[test]
fn audio_that_nobody_starts_again_is_down_and_nothing_waits_for_it() {
    // The guardian says no error of a clean exit.
    let clean = json!({"endClass":"cleanExit"});
    for says in [clean, stays_off()] {
        for link_first in [true, false] {
            let mut core = playing_at(1400);
            let down = "down PROC_STAYS_OFF".to_owned();
            let refused = "Play: PROC_STAYS_OFF".to_owned();
            if link_first {
                core.link_ends();
                assert_eq!(core.told(), [RESTARTING, "paused at 1400"]);
                core.asks(Play);
                core.audio_ended(says.clone());
                assert_eq!(core.told(), [refused.clone(), down.clone()]);
            } else {
                core.audio_ended(says.clone());
                assert_eq!(core.told(), [&down, "paused at 1400"]);
                core.link_ends();
                assert_eq!(core.told(), NOTHING);
            }
            assert!(core.core.audio_control.rests.load(Ordering::Acquire));
            core.asks(Play);
            assert_eq!(core.told(), [refused]);
            // Nothing sounds, so this is true.
            core.asks(Stop);
            assert_eq!(core.told(), ["Stop: accepted Stopped", "stopped at 0"]);
            core.pass(60 * SECOND);
            assert_eq!(core.told(), NOTHING);
            assert_eq!(core.opens_a_window(), [&down, "stopped at 0"]);
        }
    }
}

#[test]
fn once_core_is_asked_to_end_no_window_hears_that_audio_ends_too() {
    for link_first in [true, false] {
        let mut core = playing_at(1400);
        core.guardian_says::<SessionShutdownMethod>(shutdown());
        if link_first {
            core.link_ends();
        }
        core.audio_ended(json!({"endClass":"cleanExit"}));
        if !link_first {
            core.link_ends();
        }
        core.pass(60 * SECOND);
        assert_eq!(core.told(), NOTHING);
        core.asks(Play);
        assert_eq!(core.told(), ["Play: IPC_TIMEOUT"]);
    }
    // What waited gets its answer.
    let mut core = playing_at(1400);
    core.link_ends();
    core.asks(Play);
    core.asks(Seek);
    core.told();
    core.guardian_says::<SessionShutdownMethod>(shutdown());
    assert_eq!(core.told(), ["Play: IPC_TIMEOUT", "Seek: IPC_TIMEOUT"]);
}

#[test]
fn after_thirty_seconds_core_says_that_audio_is_gone_and_later_that_it_runs_all_the_same() {
    let mut core = playing_at(1400);
    core.link_ends();
    core.told();
    core.pass(25 * SECOND);
    assert_eq!(core.told(), NOTHING);
    core.pass(6 * SECOND);
    assert_eq!(core.told(), [DOWN]);
    core.pass(60 * SECOND);
    assert_eq!(core.told(), NOTHING);
    core.links(Playing, 2000, 1);
    assert_eq!(core.told(), ["running", "playing at 2000"]);

    // It counts from the last start, and a link that says nothing is none.
    core.link_ends();
    core.told();
    core.pass(20 * SECOND);
    let started = json!({"role":"audio","instance":"audio","pid":AUDIO_PID,"attempt":2,
        "processStartTime":"1"});
    core.guardian_says::<ProcStartedMethod>(started);
    core.links_in_silence();
    core.pass(9 * SECOND);
    core.link_ends();
    core.pass(16 * SECOND);
    assert_eq!(core.told(), NOTHING);
    core.pass(6 * SECOND);
    assert_eq!(core.told(), [DOWN]);

    // Audio that never came is no other case.
    let mut core = Alone::new(&[]);
    core.pass(25 * SECOND);
    assert_eq!(core.told(), NOTHING);
    core.pass(6 * SECOND);
    assert_eq!(core.told(), [DOWN]);
}

#[test]
fn a_request_waits_five_seconds_for_audio_and_goes_when_audio_is_back() {
    let mut core = playing_at(1400);
    core.pass(100 * SECOND);
    core.link_ends();
    core.told();
    core.asks(Play);
    core.pass(3 * SECOND);
    core.asks(Seek);
    assert_eq!(core.told(), NOTHING);
    core.pass(3 * SECOND);
    assert_eq!(core.told(), ["Play: AUDIO_RESTARTING"]);
    core.asks(Play);
    core.links(Paused, 1400, 1);
    assert_eq!(core.asked_for(), ["Seek 5", "Play", "load 1"]);
    core.pass(5 * SECOND);
    assert_eq!(core.told(), ["running", "paused at 1400"]);

    // A core that has just started waits until it is five seconds old, and does not say that audio has stopped.
    let mut core = Alone::new(&[]);
    core.pass(3 * SECOND);
    core.asks(Play);
    core.pass(3 * SECOND);
    assert_eq!(core.told(), ["Play: IPC_TIMEOUT"]);
    core.asks(Play);
    core.pass(3 * SECOND);
    assert_eq!(core.told(), NOTHING);
    core.pass(3 * SECOND);
    assert_eq!(core.told(), ["Play: IPC_TIMEOUT"]);
}

#[test]
fn a_stop_is_answered_at_once_and_takes_back_the_plays_before_it() {
    let mut core = playing_at(1400);
    core.link_ends();
    core.told();
    core.asks(Play);
    core.asks(Pause);
    // The transport stands already where the sound ended.
    let answers = ["Play: refused Paused", "Pause: accepted Paused"];
    assert_eq!(core.told(), [answers[0], answers[1], "paused at 1400"]);
    core.asks(Play);
    core.asks(Stop);
    let answers = ["Play: refused Stopped", "Stop: accepted Stopped"];
    assert_eq!(core.told(), [answers[0], answers[1], "stopped at 0"]);
    assert_eq!(core.opens_a_window(), [RESTARTING, "stopped at 0"]);
    core.pass(10 * SECOND);
    // Only the link was gone, and the sound went on.
    core.links(Playing, 2000, 1);
    assert_eq!(core.told(), ["running", "playing at 2000"]);
    assert_eq!(core.asked_for(), ["Stop", "load 1"]);

    // Of a core that has just started too: audio can play what the core before asked for.
    let mut core = Alone::new(&[]);
    core.asks(Stop);
    assert_eq!(core.told(), ["Stop: accepted Stopped"]);
    core.links(Playing, 2000, 1);
    assert_eq!(core.asked_for()[0], "Stop");
}

#[test]
fn a_stop_that_has_its_answer_goes_to_audio_until_audio_has_taken_it() {
    let mut core = playing_at(1400);
    core.link_ends();
    core.asks(Stop);
    core.asks(Pause);
    core.asks(Seek);
    core.links(Playing, 2000, 1);
    assert_eq!(core.asked_for(), ["Stop", "Pause", "Seek 5", "load 1"]);
    // The link ends before audio has answered. Nobody can know what it got.
    core.link_ends();
    core.told();
    core.asks(Play);
    core.links(Playing, 2100, 1);
    let asked = core.asked();
    let words: Vec<_> = asked.iter().map(|(_, word)| word.as_str()).collect();
    assert_eq!(words, ["Stop", "Pause", "Play", "load 1"]);
    let accepted = TransportResult {
        seq: 0,
        accepted: true,
        state: Stopped,
    };
    core.answers::<TransportCommandMethod>(asked[0].0.clone(), &accepted);
    // The answer to Pause does not come in ten seconds, so core begins anew with audio.
    core.pass(10 * SECOND);
    core.link_ends();
    core.links(Playing, 2200, 1);
    assert_eq!(core.asked_for(), ["Pause", "load 1"]);
}

#[test]
fn what_a_window_asked_for_goes_with_it_but_not_its_stop() {
    let mut core = playing_at(1400);
    core.link_ends();
    core.asks(Seek);
    core.asks(Stop);
    core.asks(Play);
    core.window_ends();
    core.links(Playing, 2000, 1);
    assert_eq!(core.asked_for(), ["Stop", "load 1"]);
}

#[test]
fn an_export_that_goes_with_its_window_leaves_a_line_in_the_log() {
    let mut core = Alone::new(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    core.window_exports(2 * SECOND);
    // This one belongs to somebody else and waits on.
    core.exports();
    core.window_ends();
    let lines = core.lines_of("core.exportDropped");
    let [line] = &lines[..] else {
        panic!("{lines:?}");
    };
    let level_and_code = (&line["lvl"], &line["code"]);
    assert_eq!(level_and_code, (&json!("warn"), &json!(IPC_PEER_GONE)));
    let fields = &line["f"];
    assert_eq!(fields["kind"], "export");
    assert!(fields["path"].as_str().unwrap().ends_with("out.wav"));
    assert!(fields["waited_ms"].as_u64().unwrap() >= 2000, "{line}");
    core.links(Stopped, 0, 1);
    core.export_is_recorded();
    assert_eq!(core.asked_for(), ["load 3", "export 3"]);
}

#[test]
fn a_play_waits_for_the_opening_but_not_that_of_a_window_that_is_gone_and_a_seek_does_not_wait() {
    let mut core = Alone::new(&[]);
    core.begins_to_open();
    core.links(Stopped, 0, 1);
    core.asks(Play);
    core.opens_a_window();
    core.asks(Seek);
    core.asks(Play);
    assert_eq!(core.asked_for(), ["Seek 5"]);
    core.opens(Arc::new(made_by(&[set_format()])), false);
    assert_eq!(core.asked_for(), ["Play", "load 1"]);
}

/// Audio has nothing to play before there is a document, and nobody wants it to begin long after the user asked.
#[test]
fn a_play_gets_an_error_when_the_opening_takes_too_long_and_another_one_after_that_at_once() {
    let mut core = Alone::new(&[]);
    core.begins_to_open();
    core.links(Stopped, 0, 1);
    core.told();
    let refused = |core: &mut Alone| -> Vec<Value> {
        let errors = core.window_hears().map(|(_, message)| match message {
            Envelope::Error { error, .. } if error.data.code == IPC_TIMEOUT => {
                json!(error.data.params)
            }
            other => panic!("{other:?}"),
        });
        errors.collect()
    };
    core.asks(Play);
    core.pass(Duration::from_millis(CORE_AWAY_MS - 1));
    assert_eq!(refused(&mut core), [Value::Null; 0]);
    core.pass(SECOND);
    let late = json!({"component":"audio","timeout_ms":CORE_AWAY_MS});
    assert_eq!(refused(&mut core), [late]);
    core.asks(Play);
    let opening = json!({"component":"core","timeout_ms":0});
    assert_eq!(refused(&mut core), [opening]);
}

#[test]
fn a_play_that_waits_keeps_the_count_of_the_stops_that_were_known_when_it_came() {
    let play = |core: &mut Alone, stops| core.asks_with(Play, None, stops);
    let says = |stops, epoch| {
        let mut said = audio::told(0, Stopped, json!([])).unwrap();
        (said.epoch, said.transport.epoch) = (epoch, epoch);
        said.transport.stops = stops;
        said
    };
    for (stops_again, goes, refused) in [(false, vec![Some(3)], 2), (true, vec![], 4)] {
        let mut core = Alone::new(&[]);
        core.begins_to_open();
        // It comes to a new core that has not heard of audio.
        play(&mut core, None);
        core.links_and_says(says(0, 1));
        core.audio_says::<TransportStateChangedMethod>(&says(3, 1).transport);
        // This one is newer than every Stop.
        play(&mut core, None);
        // The page may know less than core.
        play(&mut core, Some(1));
        if stops_again {
            // Another audio process has heard of more Stops, and the next Play comes before it.
            core.link_ends();
            play(&mut core, None);
            core.links_and_says(says(5, 2));
        }
        core.told();
        core.opens(Arc::new(made_by(&[set_format()])), false);
        let asked = core.asks_audio().into_iter();
        let stops = asked.filter_map(|request| match request {
            Envelope::Request { method, params, .. } if method == TRANSPORT_COMMAND => {
                Some(decode::<TransportCommand>(params).stops)
            }
            _ => None,
        });
        assert_eq!(stops.collect::<Vec<_>>(), goes);
        assert_eq!(core.told(), vec!["Play: refused Stopped"; refused]);
    }
}

#[test]
fn an_export_that_waited_for_audio_leaves_audio_with_the_newest_changes() {
    let mut core = Alone::new(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    core.exports();
    core.records(gain(-3.0));
    core.links(Stopped, 0, 1);
    let (id, word) = core.asked().pop().unwrap();
    assert_eq!(word, "load 4");
    core.answers::<EngineLoadProjectMethod>(id, &Epoch { epoch: 1 });
    core.export_is_recorded();
    assert_eq!(core.asked_for(), ["load 3", "export 3", "load 4"]);
}

#[test]
fn the_line_has_an_end_and_a_stop_finds_room_all_the_same() {
    let mut core = playing_at(1400);
    core.link_ends();
    core.told();
    for _ in 0..FORWARD_LIMIT {
        core.asks(Seek);
    }
    assert_eq!(core.told(), NOTHING);
    core.asks(Seek);
    assert_eq!(core.told(), ["Seek: IPC_TIMEOUT"]);
    core.asks(Stop);
    assert_eq!(core.told(), ["Stop: accepted Stopped", "stopped at 0"]);
    core.links(Playing, 2000, 1);
    let asked = core.asked_for();
    assert_eq!(asked.len(), FORWARD_LIMIT + 2);
    assert_eq!(asked[FORWARD_LIMIT..], ["Stop", "load 1"]);
}
