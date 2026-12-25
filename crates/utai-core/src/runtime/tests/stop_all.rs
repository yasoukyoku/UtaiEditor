// SPDX-License-Identifier: GPL-3.0-or-later
//! What core does with a Stop of the report window that no audio process took, in each order in which it can come.
use super::{
    alone::Alone,
    away::{NOTHING, RESTARTING, SECOND, playing_at, stays_off},
    back::load,
    *,
};
use TransportOp::{Pause, Play, Seek, Stop};
use TransportState::{Held, Playing, Stopped};

/// The count that audio tells of in [`audio::told`].
const BEFORE: u32 = 2;

/// What an audio process says of itself that has done nothing yet, but has heard of so many Stops.
fn begins_after(epoch: u32, stops: u32) -> EngineDescription {
    let mut said = audio::told(0, Stopped, json!([])).unwrap();
    let transport = &mut said.transport;
    (transport.seq, transport.frame, transport.epoch) = (0, 0, epoch);
    transport.stops = stops;
    said.epoch = epoch;
    said
}
fn comes_back(core: &mut Alone, epoch: u32, stops: u32) {
    core.links_and_says(begins_after(epoch, stops));
}

/// What the window has heard of the transport since the last call: the state, the frame and the count of the Stops.
fn transport(core: &mut Alone) -> Vec<(TransportState, i64, u32)> {
    let heard = core
        .window_hears()
        .filter_map(|(_, message)| match message {
            Envelope::Notification { method, params } if method == TRANSPORT_STATE_CHANGED => {
                let changed: TransportChanged = decode(params);
                Some((changed.state, changed.frame, changed.stops))
            }
            _ => None,
        });
    heard.collect()
}
/// The commands that audio has got since the last call, each with its count of the Stops.
fn commands(core: &mut Alone) -> Vec<(TransportOp, Option<u32>)> {
    let commands = core
        .asks_audio()
        .into_iter()
        .filter_map(|asked| match asked {
            Envelope::Request { method, params, .. } if method == TRANSPORT_COMMAND => {
                Some(decode::<TransportCommand>(params))
            }
            _ => None,
        });
    commands
        .map(|command| (command.op, command.stops))
        .collect()
}

#[test]
fn a_stop_while_audio_is_away_is_there_at_once_and_the_next_play_is_newer_than_it() {
    let off = "down PROC_STAYS_OFF";
    for (what, status) in [
        ("restarts", RESTARTING),
        ("off", off),
        ("linked", RESTARTING),
    ] {
        let mut core = playing_at(1400);
        core.link_ends();
        match what {
            "off" => core.audio_ended(stays_off()),
            // The next process has the count already, but core has not heard what it says.
            "linked" => core.links_in_silence(),
            _ => {}
        }
        core.told();
        assert!(core.guardian_counts_a_stop(BEFORE + 1), "{what}");
        assert_eq!(transport(&mut core), [(Stopped, 0, BEFORE + 1)], "{what}");
        assert_eq!(core.opens_a_window(), [status, "stopped at 0"], "{what}");
        if what == "restarts" {
            comes_back(&mut core, 2, BEFORE + 1);
            let mut asked = core.asked();
            // It stands at the beginning anyway. An audio that lived on would hear of the Stop now.
            assert_eq!(asked.pop().unwrap().1, "Stop");
            let (asked, id) = load(asked);
            assert_eq!(asked, ["Seek 0", "load 1"]);
            core.answers::<EngineLoadProjectMethod>(id, &Epoch { epoch: 2 });
            // From a window that knew what core has told, and from one that says no count.
            for stops in [Some(BEFORE + 1), None] {
                core.asks_with(Play, None, stops);
                assert_eq!(commands(&mut core), [(Play, Some(BEFORE + 1))]);
            }
        }
        let logged = &core.logged("transport.stopAll")[0];
        let expected = json!({"stops":BEFORE + 1,"state":"paused","frame":1400});
        assert_eq!(*logged, expected);
    }
}

#[test]
fn a_stop_that_audio_has_told_of_first_changes_nothing_when_the_guardian_tells_it_too() {
    // It was pressed just before audio was linked. The user has pressed Play since.
    let mut core = playing_at(1400);
    core.link_ends();
    comes_back(&mut core, 2, BEFORE + 2);
    core.told();
    core.asked();
    let mut plays = begins_after(2, BEFORE + 2).transport;
    (plays.state, plays.seq) = (Playing, core.core.transport_seq);
    core.audio_says::<TransportStateChangedMethod>(&plays);
    assert_eq!(transport(&mut core), [(Playing, 0, BEFORE + 2)]);
    // Neither that one nor the one before it.
    for stops in [BEFORE + 1, BEFORE + 2] {
        assert!(!core.guardian_counts_a_stop(stops));
        assert_eq!(core.told(), NOTHING);
        assert_eq!(core.asked_for(), NOTHING);
    }
    assert_eq!(core.logged("transport.stopAll"), [json!(null); 0]);
}

#[test]
fn each_of_two_stops_counts_and_the_count_never_goes_down() {
    let mut core = playing_at(1400);
    core.link_ends();
    core.told();
    for stops in [BEFORE + 1, BEFORE + 2] {
        assert!(core.guardian_counts_a_stop(stops));
        assert_eq!(transport(&mut core), [(Stopped, 0, stops)]);
    }
    // What the ended process had said before knows of neither.
    let mut late = begins_after(1, BEFORE).transport;
    (late.state, late.frame) = (Playing, 1500);
    core.audio_says::<TransportStateChangedMethod>(&late);
    assert_eq!(core.told(), NOTHING);
    // Only the link was gone, and the guardian could not reach this process.
    core.links(Playing, 2000, 1);
    let told = transport(&mut core);
    assert_eq!(told, [(Playing, 2000, BEFORE + 2)]);
    assert_eq!(core.asked_for(), ["Stop", "load 1"]);
}

#[test]
fn an_audio_whose_end_core_has_not_seen_yet_is_asked_to_stop_and_leaves_no_old_place() {
    let position = |core: &mut Alone| {
        let position = TransportPosition {
            epoch: 1,
            frame: 1500,
        };
        core.audio_says::<TransportPositionMethod>(&position);
    };
    // The guardian has seen the end of the process before core has. Its last words are still on their way.
    let mut core = playing_at(1400);
    assert!(core.guardian_counts_a_stop(BEFORE + 1));
    assert_eq!(transport(&mut core), [(Stopped, 0, BEFORE + 1)]);
    assert_eq!(core.asked_for(), ["Stop"]);
    let mut plays = begins_after(1, BEFORE).transport;
    (plays.state, plays.frame) = (Playing, 1500);
    core.audio_says::<TransportStateChangedMethod>(&plays);
    position(&mut core);
    core.link_ends();
    assert_eq!(core.told(), [RESTARTING, "stopped at 0"]);
    comes_back(&mut core, 2, BEFORE + 1);
    assert_eq!(core.asked_for(), ["Seek 0", "load 1", "Stop"]);

    // It lives, and only the guardian could not send it anything. So it does not know the count.
    let mut core = playing_at(1400);
    core.guardian_counts_a_stop(BEFORE + 1);
    let stop = core.asked().remove(0);
    position(&mut core);
    core.told();
    let accepted = TransportResult {
        seq: core.core.transport_seq,
        accepted: true,
        state: Stopped,
    };
    core.answers::<TransportCommandMethod>(stop.0, &accepted);
    let mut stopped = begins_after(1, BEFORE).transport;
    (stopped.frame, stopped.seq) = (500, core.core.transport_seq);
    core.audio_says::<TransportStateChangedMethod>(&stopped);
    // It returned to where the last Play began.
    assert_eq!(transport(&mut core), [(Stopped, 500, BEFORE + 1)]);

    // Not even core can send it anything. The next link gets it.
    let mut core = playing_at(1400);
    core.core.audio.as_ref().unwrap().close(Duration::ZERO);
    core.guardian_counts_a_stop(BEFORE + 1);
    assert_eq!(core.told(), ["stopped at 0", RESTARTING, "stopped at 0"]);
}

#[test]
fn a_play_from_before_the_stop_does_not_go_to_an_audio_that_has_not_heard_of_it() {
    for lost_the_link in [false, true] {
        let mut core = playing_at(1400);
        if lost_the_link {
            core.link_ends();
        }
        core.guardian_counts_a_stop(BEFORE + 1);
        if lost_the_link {
            // It is the same process.
            comes_back(&mut core, 1, BEFORE);
        }
        core.asked();
        core.told();
        // Of a window that had not heard of the Stop.
        core.asks_with(Play, None, Some(BEFORE));
        assert_eq!(core.told(), ["Play: refused Stopped"], "{lost_the_link}");
        assert_eq!(commands(&mut core), []);
        core.asks_with(Play, None, Some(BEFORE + 1));
        assert_eq!(commands(&mut core), [(Play, Some(BEFORE + 1))]);
    }
}

#[test]
fn a_sound_that_was_held_as_audio_ended_is_not_held_any_more_after_the_stop() {
    let mut held = begins_after(1, BEFORE);
    held.transport.state = Held;
    held.transport.hold = Some(Hold {
        error: app_error(ErrorCode::AudioOutputLost, json!({}), ""),
        progress: None,
    });
    let mut core = Alone::new(&[set_format()]);
    core.links_and_says(held);
    assert!(core.core.shown_transport().unwrap().hold.is_some());
    core.guardian_counts_a_stop(BEFORE + 1);
    let shown = core.core.shown_transport().unwrap();
    assert_eq!((shown.state, shown.hold), (Stopped, None));
}

#[test]
fn a_play_that_waits_is_taken_back_and_a_seek_and_an_export_are_not() {
    let mut core = Alone::new(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    core.links(Playing, 500, 1);
    core.link_ends();
    core.asks(Pause);
    core.asks(Seek);
    core.asks(Play);
    core.exports();
    core.told();
    assert!(core.guardian_counts_a_stop(BEFORE + 1));
    assert_eq!(core.told(), ["Play: refused Stopped", "stopped at 0"]);
    core.asked();
    comes_back(&mut core, 2, BEFORE + 1);
    let mut asked = core.asked();
    // The Seek came before the Stop, so audio stands at the beginning after both.
    let (last, stop) = (asked.pop().unwrap(), asked.pop().unwrap());
    assert_eq!((stop.1.as_str(), last.1.as_str()), ("Seek 5", "Stop"));
    let (_, id) = load(asked);
    core.answers::<EngineLoadProjectMethod>(id, &Epoch { epoch: 2 });
    core.export_is_recorded();
    assert_eq!(core.asked_for(), ["export 3"]);

    // While a new audio process loads the project, a Play waits too.
    let mut core = playing_at(1400);
    core.link_ends();
    comes_back(&mut core, 2, BEFORE);
    core.asks(Play);
    core.asked();
    core.told();
    assert!(core.guardian_counts_a_stop(BEFORE + 1));
    assert_eq!(core.told(), ["Play: refused Stopped", "stopped at 0"]);
}

#[test]
fn another_document_and_a_stop_go_together_in_either_order() {
    let another = || Arc::new(made_by(&[set_format(), add_track()]));
    for stop_first in [true, false] {
        let mut core = playing_at(1400);
        core.link_ends();
        core.told();
        let stops = |core: &mut Alone| assert!(core.guardian_counts_a_stop(BEFORE + 1));
        if stop_first {
            stops(&mut core);
        }
        core.opens(another(), true);
        if !stop_first {
            stops(&mut core);
        }
        let last = transport(&mut core).pop().unwrap();
        assert_eq!(last, (Stopped, 0, BEFORE + 1));
        comes_back(&mut core, 2, BEFORE + 1);
        assert_eq!(core.asked_for(), ["Seek 0", "load 2", "Stop"]);
    }
}

#[test]
fn a_core_that_has_heard_of_no_audio_yet_takes_back_what_waits_and_knows_the_count() {
    let mut core = Alone::new(&[set_format()]);
    core.asks(Play);
    assert!(core.guardian_counts_a_stop(1));
    // There is no place that the windows could show.
    assert_eq!(core.told(), ["Play: refused Stopped"]);
    core.asks(Play);
    // Audio plays what it had from a core before this one, and could not hear of the Stop either.
    let mut said = begins_after(1, 0);
    said.transport.state = Playing;
    core.links_and_says(said);
    assert_eq!(transport(&mut core), [(Playing, 0, 1)]);
    // The first one was pressed before the Stop, and the second one after it.
    assert_eq!(commands(&mut core), [(Stop, Some(1)), (Play, Some(1))]);
}

#[test]
fn a_core_that_ends_stops_audio_by_itself() {
    let mut core = playing_at(1400);
    let shutdown = json!({"reason":"test","deadlineMs":3000});
    core.guardian_says::<SessionShutdownMethod>(shutdown);
    core.asked();
    assert!(!core.guardian_counts_a_stop(BEFORE + 1));
    assert_eq!(core.told(), NOTHING);
    assert_eq!(core.asked_for(), NOTHING);
}

#[test]
fn an_audio_that_stays_off_gets_no_stop_when_the_user_starts_it_again() {
    let mut core = playing_at(1400);
    core.link_ends();
    core.audio_ended(stays_off());
    core.guardian_counts_a_stop(BEFORE + 1);
    core.asks_to_start_again();
    core.guardian_starts_audio(Ok(()));
    core.told();
    core.pass(SECOND);
    comes_back(&mut core, 2, BEFORE + 1);
    assert_eq!(core.asked_for(), ["Seek 0", "load 1"]);
}

#[test]
fn the_whole_core_answers_the_guardian_and_tells_its_windows() {
    let (mut core, mut client) = Running::with(&[set_format()]);
    core.audio.stop();
    while client.notice::<EngineStatusMethod>(5).state != EngineState::Restarting {}
    client.saved.clear();
    let sender = core.guardian.connection.sender();
    for (stops, stopped) in [(1, true), (1, false)] {
        let id = sender.allocate_request_id().unwrap();
        let request = StopAll { stops };
        sender
            .send_request::<TransportStopAllMethod>(id.clone(), &request, SendWait::NoWait)
            .unwrap();
        let answer = loop {
            match core.guardian.events.recv_timeout(DEADLINE).unwrap() {
                ConnectionEvent::Event(Event::Message(
                    answer @ (Envelope::Response { .. } | Envelope::Error { .. }),
                )) => break answer,
                ConnectionEvent::Ended(reason) => panic!("{reason:?}"),
                _ => {}
            }
        };
        assert!(matches!(&answer, Envelope::Response { id: of, .. } if *of == id));
        let said = envelope::typed_result::<TransportStopAllMethod>(&answer, "guardian").unwrap();
        assert_eq!(said.stopped, stopped);
    }
    let until = Instant::now() + DEADLINE;
    let told = loop {
        // The first one tells that audio has ended.
        let told = client.notice_until::<TransportStateChangedMethod>(until);
        if told.stops > 0 {
            break (told.state, told.frame, told.stops);
        }
    };
    assert_eq!(told, (Stopped, 0, 1));
    core.end();
}
