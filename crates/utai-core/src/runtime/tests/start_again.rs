// SPDX-License-Identifier: GPL-3.0-or-later
//! The user asks for the sound that stays off.
use super::{
    alone::{AUDIO_PID, Alone},
    away::{NOTHING, RESTARTING, SECOND, playing_at, stays_off},
    back::{KEPT_BACK, comes_back, load},
    *,
};
use TransportOp::{Pause, Play};

const DOWN: &str = "down PROC_STAYS_OFF";
const ACCEPTED: &str = "StartAgain: accepted";

/// A core that has heard that audio stays off, 1400 frames after the beginning.
fn off() -> Alone {
    let mut core = playing_at(1400);
    core.link_ends();
    core.audio_ended(stays_off());
    core.told();
    core
}
fn started(core: &mut Alone) {
    let started = json!({"role":"audio","instance":"audio","pid":AUDIO_PID,"processStartTime":"1"});
    core.guardian_says::<ProcStartedMethod>(started);
}

#[test]
fn the_guardian_starts_an_audio_that_stays_off_and_core_brings_it_to_the_place() {
    let mut core = off();
    core.pass(60 * SECOND);
    core.asks_to_start_again();
    // Nothing is said before the guardian has said that there will be an audio.
    assert_eq!(core.told(), NOTHING);
    core.guardian_starts_audio(Ok(()));
    assert_eq!(core.told(), [RESTARTING, ACCEPTED]);
    assert!(!core.core.audio_control.rests.load(Ordering::Acquire));
    // As while audio is away for any other reason, a Play waits, here until audio has the project.
    started(&mut core);
    core.asks(Play);
    comes_back(&mut core, 2);
    let (asked, id) = load(core.asked());
    assert_eq!(asked, ["Seek 1400", "Pause", "load 1"]);
    core.answers::<EngineLoadProjectMethod>(id, &Epoch { epoch: 2 });
    assert_eq!(core.asked_for(), ["Play"]);

    // The thirty seconds count from the press.
    let mut core = off();
    core.pass(60 * SECOND);
    core.asks_to_start_again();
    core.guardian_starts_audio(Ok(()));
    core.told();
    core.pass(25 * SECOND);
    assert_eq!(core.told(), NOTHING);
    core.pass(6 * SECOND);
    assert_eq!(core.told(), ["down IPC_PEER_GONE"]);
}

#[test]
fn an_audio_that_starts_without_a_request_of_this_core_does_not_stay_off() {
    // A core before it can have asked.
    let mut core = off();
    started(&mut core);
    assert_eq!(core.told(), [RESTARTING]);
    assert!(!core.core.audio_control.rests.load(Ordering::Acquire));
    core.pass(25 * SECOND);
    assert_eq!(core.told(), NOTHING);

    // The guardian answers too late, and starts audio all the same.
    let mut core = off();
    core.asks_to_start_again();
    core.pass(9 * SECOND);
    assert_eq!(core.told(), NOTHING);
    core.pass(2 * SECOND);
    assert_eq!(core.told(), ["StartAgain: IPC_TIMEOUT"]);
    core.guardian_starts_audio(Ok(()));
    assert_eq!(core.told(), NOTHING);
    started(&mut core);
    assert_eq!(core.told(), [RESTARTING]);
}

#[test]
fn an_audio_that_the_guardian_could_not_end_comes_back_once_it_has_gone() {
    let mut core = playing_at(1400);
    let mut end = stays_off();
    end["error"]["code"] = json!("PROC_NOT_ENDING");
    core.audio_ended(end);
    core.link_ends();
    assert_eq!(core.told(), ["down PROC_NOT_ENDING", "paused at 1400"]);
    core.asks(Play);
    assert_eq!(core.told(), ["Play: PROC_NOT_ENDING"]);
    core.pass(60 * SECOND);
    // It has gone, and the next one starts in five seconds. From now on a Play waits as for any other start.
    let restarting =
        json!({"role":"audio","instance":"audio","attempt":3,"budgetRemaining":0,"backoffMs":5000});
    core.guardian_says::<ProcRestartingMethod>(restarting);
    assert_eq!(core.told(), [RESTARTING]);
    assert!(!core.core.audio_control.rests.load(Ordering::Acquire));
    core.asks(Play);
    core.pass(4 * SECOND);
    assert_eq!(core.told(), NOTHING);
    started(&mut core);
    comes_back(&mut core, 2);
    let (_, id) = load(core.asked());
    core.answers::<EngineLoadProjectMethod>(id, &Epoch { epoch: 2 });
    assert_eq!(core.asked_for(), ["Play"]);
}

#[test]
fn a_start_that_fails_or_ends_is_down_again_and_the_user_can_ask_once_more() {
    let mut core = off();
    for more in [json!({"pid":null}), json!({"pid":AUDIO_PID + 1})] {
        core.asks_to_start_again();
        core.guardian_starts_audio(Ok(()));
        assert_eq!(core.told(), [RESTARTING, ACCEPTED]);
        core.asks(Play);
        let mut end = stays_off();
        end["pid"] = more["pid"].clone();
        core.audio_ended(end);
        assert_eq!(core.told(), ["Play: PROC_STAYS_OFF", DOWN]);
        assert!(core.core.audio_control.rests.load(Ordering::Acquire));
    }
}

#[test]
fn a_start_that_the_guardian_refuses_changes_nothing() {
    let mut core = off();
    core.asks_to_start_again();
    let detail = "Nobody knows whether the last process has ended.";
    let refused = app_error(
        ErrorCode::ProcNotEnding,
        json!({"component":"audio"}),
        detail,
    );
    core.guardian_starts_audio(Err(refused));
    core.asks(Play);
    assert_eq!(
        core.told(),
        ["StartAgain: PROC_NOT_ENDING", "Play: PROC_STAYS_OFF"]
    );
    assert!(core.core.audio_control.rests.load(Ordering::Acquire));
    // Once core is asked to end it asks for no process any more.
    core.guardian_says::<SessionShutdownMethod>(json!({"reason":"test","deadlineMs":3000}));
    core.asks_to_start_again();
    assert_eq!(core.told(), ["StartAgain: IPC_TIMEOUT"]);
    core.guardian_has_heard_nothing();
}

#[test]
fn an_audio_that_does_not_stay_off_needs_no_other_start() {
    let mut core = playing_at(1400);
    core.asks_to_start_again();
    assert_eq!(core.told(), [ACCEPTED]);
    core.link_ends();
    core.asks_to_start_again();
    assert_eq!(core.told(), [RESTARTING, "paused at 1400", ACCEPTED]);
    assert_eq!(core.asked_for(), NOTHING);
    core.guardian_has_heard_nothing();
}

#[test]
fn a_project_that_core_keeps_back_is_sent_once_more_and_its_next_end_is_one_too_many_again() {
    let mut core = playing_at(1400);
    core.link_ends();
    for epoch in [2, 3] {
        comes_back(&mut core, epoch);
        core.asked();
        core.link_ends();
    }
    comes_back(&mut core, 4);
    core.asked();
    assert_eq!(core.told().last().unwrap(), KEPT_BACK);
    core.asks_to_start_again();
    assert_eq!(core.told(), [RESTARTING, ACCEPTED]);
    // The Play waits for this load, and the guardian has nothing to do with it.
    core.asks(Play);
    assert_eq!(core.told(), NOTHING);
    assert_eq!(core.asked_for(), ["load 1"]);
    core.guardian_has_heard_nothing();
    core.link_ends();
    core.told();
    comes_back(&mut core, 5);
    assert_eq!(core.told(), [KEPT_BACK, "Play: AUDIO_LOAD_ENDED"]);
    let error = core.core.engine.error.clone().unwrap();
    assert_eq!(json!(error.params), json!({"times":3}));

    // While audio is away the next one gets it, and an answer makes all well.
    core.link_ends();
    core.asks_to_start_again();
    core.told();
    core.asked();
    comes_back(&mut core, 6);
    let (_, id) = load(core.asked());
    core.answers::<EngineLoadProjectMethod>(id, &Epoch { epoch: 6 });
    assert_eq!(core.told().last().unwrap(), "running");
    core.link_ends();
    comes_back(&mut core, 7);
    load(core.asked());
}

#[test]
fn the_whole_core_looks_for_audio_again_after_the_user_has_asked_for_it() {
    let (mut core, mut client) = Running::with(&[set_format()]);
    // The stand-in answers in order, so after this it has answered to its load too.
    let pause = audio::ask(&client, Pause);
    client.result::<TransportCommandMethod>(&pause, 5).unwrap();
    core.audio.stop();
    let mut ended = stays_off();
    ended["role"] = json!("audio");
    ended["instance"] = json!("sound");
    ended["pid"] = json!(std::process::id());
    ended["lastLogLines"] = json!([]);
    let sender = core.guardian.connection.sender();
    sender
        .send_notification::<ProcEndedMethod>(&decode(ended), SendWait::NoWait)
        .unwrap();
    while client.notice::<EngineStatusMethod>(5).state != EngineState::Down {}
    let start = client.send::<EngineStartAgainMethod>(&Empty {});
    let asked = loop {
        let event = core.guardian.events.recv_timeout(DEADLINE).unwrap();
        if let ConnectionEvent::Event(Event::Message(Envelope::Request { id, method, params })) =
            event
        {
            assert_eq!(method, PROC_START_AGAIN);
            assert_eq!(params, json!({"instance":"sound"}));
            break id;
        }
    };
    sender
        .send_response::<ProcStartAgainMethod>(asked, &Empty {}, SendWait::NoWait)
        .unwrap();
    client.result::<EngineStartAgainMethod>(&start, 5).unwrap();
    let options = Options {
        epoch: 2,
        ..Options::default()
    };
    core.audio = utai_stand_in_audio::start(core.run.clone(), options).unwrap();
    until(|| core.engine_status().epoch == Some(2));
    core.end();
}
