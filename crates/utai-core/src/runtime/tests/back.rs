// SPDX-License-Identifier: GPL-3.0-or-later
//! What a new audio process gets from core, and what the windows hear of it.
use super::{
    alone::Alone,
    away::{NOTHING, RESTARTING, SECOND, playing_at},
    *,
};
use TransportOp::{Pause, Play, Seek, Stop};
use TransportState::{Held, Paused, Playing, Stopped};

pub(super) const KEPT_BACK: &str = "running AUDIO_LOAD_ENDED";

/// What a new process says of itself. It has done nothing yet.
fn begins(epoch: u32) -> EngineDescription {
    let mut said = audio::told(0, Stopped, json!([])).unwrap();
    said.epoch = epoch;
    said.transport = TransportChanged {
        seq: 0,
        state: Stopped,
        frame: 0,
        epoch,
        hold: None,
        stops: said.transport.stops,
    };
    said
}
pub(super) fn comes_back(core: &mut Alone, epoch: u32) {
    core.links_and_says(begins(epoch));
}
fn says(core: &mut Alone, state: TransportState, frame: i64, epoch: u32) {
    let mut changed = audio::told(0, state, json!([])).unwrap().transport;
    (changed.frame, changed.epoch) = (frame, epoch);
    changed.seq = core.core.transport_seq;
    core.audio_says::<TransportStateChangedMethod>(&changed);
}
/// Takes the id of the load, which must be the last request.
pub(super) fn load(asked: Vec<super::alone::Asked>) -> (Vec<String>, Id) {
    let (id, word) = asked.last().unwrap().clone();
    assert!(word.starts_with("load"), "{word}");
    (asked.into_iter().map(|(_, word)| word).collect(), id)
}

#[test]
fn a_new_audio_gets_the_place_before_the_project_and_never_plays_by_itself() {
    for (state, place, shown) in [
        (Playing, &["Seek 1400", "Pause"][..], "paused at 1400"),
        (Paused, &["Seek 500", "Pause"], "paused at 500"),
        (Held, &["Seek 500", "Pause"], "paused at 500"),
        (Stopped, &["Seek 500"], "stopped at 500"),
    ] {
        let mut core = Alone::new(&[set_format()]);
        core.links(state.clone(), 500, 1);
        let position = TransportPosition {
            epoch: 1,
            frame: 1400,
        };
        core.audio_says::<TransportPositionMethod>(&position);
        core.asked();
        core.link_ends();
        core.told();
        comes_back(&mut core, 2);
        let (asked, id) = load(core.asked());
        assert_eq!(asked, [place, &["load 1"]].concat(), "{state:?}");
        // The windows do not see the beginning that the new process comes with.
        assert_eq!(core.told(), NOTHING);
        assert_eq!(core.opens_a_window(), [RESTARTING, shown]);
        core.answers::<EngineLoadProjectMethod>(id, &Epoch { epoch: 2 });
        assert_eq!(core.told(), ["running"]);
        assert_eq!(core.asked_for(), NOTHING);
    }
}

#[test]
fn the_place_is_the_last_one_that_audio_told_of() {
    let position = |core: &mut Alone, epoch, frame| {
        core.audio_says::<TransportPositionMethod>(&TransportPosition { epoch, frame })
    };
    let place = |core: &mut Alone, epoch| {
        core.link_ends();
        comes_back(core, epoch);
        core.asked_for()[0].clone()
    };
    let mut core = playing_at(2_880_000);
    // A Stop and a Play after a minute.
    says(&mut core, Playing, 0, 1);
    assert_eq!(place(&mut core, 2), "Seek 0");
    // A Seek while it plays.
    says(&mut core, Playing, 0, 2);
    position(&mut core, 2, 2_880_000);
    says(&mut core, Playing, 480_000, 2);
    assert_eq!(place(&mut core, 3), "Seek 480000");
    says(&mut core, Playing, 0, 3);
    position(&mut core, 3, 4_800);
    // One of the process before says nothing.
    position(&mut core, 2, 9_600);
    assert_eq!(place(&mut core, 4), "Seek 4800");
    // It has not even been set when this process ends too.
    assert_eq!(place(&mut core, 5), "Seek 4800");
}

#[test]
fn what_the_user_asked_for_while_audio_was_away_changes_the_place() {
    for (op, place) in [
        (Pause, &["Seek 1400", "Pause", "load 1", "Pause"][..]),
        (Stop, &["Seek 0", "load 1", "Stop"]),
        (Seek, &["Seek 1400", "Pause", "load 1", "Seek 5"]),
    ] {
        let mut core = playing_at(1400);
        core.link_ends();
        core.asks(op);
        comes_back(&mut core, 2);
        assert_eq!(core.asked_for(), place);
    }
}

#[test]
fn a_play_waits_for_the_answer_to_the_first_load() {
    let answer = |core: &mut Alone, id, answer: &str| match answer {
        "good" => core.answers::<EngineLoadProjectMethod>(id, &Epoch { epoch: 2 }),
        _ => {
            let error = app_error(ErrorCode::AudioOutputUnavailable, json!({}), "");
            let error = RpcError::application(error);
            core.hears_audio(Envelope::Error {
                id: Some(id),
                error,
            });
        }
    };
    let refused = [
        "running AUDIO_OUTPUT_UNAVAILABLE",
        "Play: AUDIO_OUTPUT_UNAVAILABLE",
    ];
    for (says, told, asked) in [
        ("good", &["running"][..], &["Play"][..]),
        ("none", &refused, &[]),
    ] {
        let mut core = playing_at(1400);
        core.link_ends();
        core.asks(Play);
        comes_back(&mut core, 2);
        core.asks(Seek);
        core.told();
        let mut requests = core.asked();
        // The Seek does not wait for a project.
        assert_eq!(requests.pop().unwrap().1, "Seek 5");
        let (_, id) = load(requests);
        answer(&mut core, id, says);
        assert_eq!(core.told(), told);
        assert_eq!(core.asked_for(), asked);
    }

    // Only the wait has a limit.
    let mut core = playing_at(1400);
    core.pass(100 * SECOND);
    core.link_ends();
    comes_back(&mut core, 2);
    core.told();
    let mut asked = core.asked();
    let (id, _) = asked.pop().unwrap();
    for (id, _) in asked {
        let accepted = TransportResult {
            seq: 0,
            accepted: true,
            state: Paused,
        };
        core.answers::<TransportCommandMethod>(id, &accepted);
    }
    core.asks(Play);
    core.pass(6 * SECOND);
    assert_eq!(core.told(), ["Play: AUDIO_RESTARTING"]);
    core.asks(Play);
    core.pass(4 * SECOND);
    assert_eq!(core.told(), ["running IPC_TIMEOUT", "Play: IPC_TIMEOUT"]);
    answer(&mut core, id, "good");
    assert_eq!(core.told(), ["running"]);
    core.asks(Play);
    assert_eq!(core.asked_for(), ["Play"]);
}

#[test]
fn the_place_goes_with_its_document_and_with_the_length_of_its_frames() {
    let another = || Arc::new(made_by(&[set_format(), add_track()]));
    // While audio is away.
    let mut core = playing_at(1400);
    core.link_ends();
    core.told();
    core.opens(another(), true);
    assert_eq!(core.told(), ["stopped at 0"]);
    comes_back(&mut core, 2);
    assert_eq!(core.asked_for(), ["Seek 0", "load 2"]);

    // The guardian was first, and what audio had said before its end comes only then.
    let mut core = playing_at(1400);
    core.audio_ended(json!({}));
    core.opens(another(), true);
    core.told();
    let mut late = audio::told(0, Playing, json!([])).unwrap().transport;
    (late.seq, late.frame) = (0, 1500);
    core.audio_says::<TransportStateChangedMethod>(&late);
    assert_eq!(core.told(), NOTHING);
    core.link_ends();
    comes_back(&mut core, 2);
    assert_eq!(core.asked_for(), ["Seek 0", "load 2"]);

    let mut core = playing_at(1400);
    core.link_ends();
    core.told();
    core.records(set_format());
    assert_eq!(core.told(), ["stopped at 0"]);
    // Another command does not touch it.
    core.asks(Pause);
    core.told();
    core.records(add_track());
    assert_eq!(core.told(), NOTHING);

    // While the journal is being opened. The place comes at once, and goes again if it is not of what the journal gives.
    for (new, asked) in [
        (false, &["load 2"][..]),
        (true, &["Stop", "load 0", "load 2"]),
    ] {
        let mut core = playing_at(1400);
        core.link_ends();
        core.core.document = State::Opening(Default::default());
        comes_back(&mut core, 2);
        assert_eq!(core.asked_for(), ["Seek 1400", "Pause"]);
        core.opens(another(), new);
        assert_eq!(core.asked_for(), asked);
    }
}

#[test]
fn an_audio_that_knows_of_a_later_stop_of_the_report_window_begins_at_the_beginning() {
    let mut core = playing_at(1400);
    core.link_ends();
    core.told();
    let mut said = audio::told(0, Stopped, json!([])).unwrap();
    (said.epoch, said.transport.epoch, said.transport.frame) = (2, 2, 0);
    said.transport.stops += 1;
    core.links_and_says(said);
    assert_eq!(core.told(), ["stopped at 0"]);
    let (asked, id) = load(core.asked());
    assert_eq!(asked, ["load 1"]);
    core.answers::<EngineLoadProjectMethod>(id, &Epoch { epoch: 2 });
    assert_eq!(core.told(), ["running"]);
}

#[test]
fn a_new_audio_that_has_nothing_to_load_runs_at_once() {
    let mut core = Alone::new(&[]);
    core.links(Playing, 500, 1);
    core.link_ends();
    core.asks(Play);
    core.told();
    comes_back(&mut core, 2);
    assert_eq!(core.told(), ["running"]);
    assert_eq!(core.asked_for(), ["Seek 500", "Pause", "Play"]);

    // Also if the document goes away while audio has its project.
    let mut core = playing_at(1400);
    core.link_ends();
    comes_back(&mut core, 2);
    core.told();
    core.opens(Arc::new(made_by(&[])), true);
    assert_eq!(core.told(), ["running"]);
}

#[test]
fn what_waits_is_not_for_the_document_that_takes_the_place() {
    let another = || Arc::new(made_by(&[set_format(), add_track()]));
    let mut core = playing_at(1400);
    core.link_ends();
    for op in [Pause, Seek, Play] {
        core.asks(op);
    }
    core.told();
    core.opens(another(), true);
    let refused = ["Seek: refused Stopped", "Play: refused Stopped"];
    assert_eq!(core.told(), [refused[0], refused[1], "stopped at 0"]);
    comes_back(&mut core, 2);
    // The Pause has its answer, and the audio that it was for could have lived on.
    assert_eq!(core.asked_for(), ["Seek 0", "load 2", "Pause"]);

    // While a new audio loads the document before.
    let mut core = playing_at(1400);
    core.link_ends();
    comes_back(&mut core, 2);
    core.asks(Play);
    core.told();
    core.asked();
    core.opens(another(), true);
    assert_eq!(core.told(), ["Play: refused Stopped"]);
    let (asked, id) = load(core.asked());
    assert_eq!(asked, ["Stop", "load 0", "load 2"]);
    core.answers::<EngineLoadProjectMethod>(id, &Epoch { epoch: 2 });
    assert_eq!(core.asked_for(), NOTHING);
}

#[test]
fn an_audio_that_does_not_take_the_place_is_let_go_and_the_next_one_gets_it() {
    let mut core = playing_at(1400);
    core.link_ends();
    comes_back(&mut core, 2);
    core.told();
    core.pass(11 * SECOND);
    assert!(core.has_let_audio_go());
    core.link_ends();
    // The windows have never heard that it runs.
    assert_eq!(core.told(), ["paused at 1400"]);
    comes_back(&mut core, 2);
    assert_eq!(core.asked_for(), ["Seek 1400", "Pause", "load 1"]);
}

#[test]
fn an_audio_that_ends_right_after_its_first_word_does_not_run() {
    // Nothing is loaded, so the place is the last thing that core sends.
    let mut core = Alone::new(&[]);
    core.links(Stopped, 500, 1);
    core.link_ends();
    core.told();
    core.links_in_silence();
    let (id, _) = core.asked().pop().unwrap();
    // The end of the link is behind the answer.
    core.core.audio.as_ref().unwrap().close(Duration::ZERO);
    core.answers::<EngineDescribeMethod>(id, &begins(2));
    core.link_ends();
    assert_eq!(core.told(), ["stopped at 500"]);
    comes_back(&mut core, 3);
    assert_eq!(core.asked_for(), ["Seek 500"]);
    assert_eq!(core.told(), ["running"]);
}

#[test]
fn a_document_does_not_go_on_with_the_transport_of_the_one_before() {
    let another = || Arc::new(made_by(&[set_format(), add_track()]));
    // Audio plays, but the document has nothing that sounds.
    let mut core = Alone::new(&[]);
    comes_back(&mut core, 1);
    core.asks(Play);
    let (id, word) = core.asked().pop().unwrap();
    assert_eq!(word, "Play");
    let plays = TransportResult {
        seq: 1,
        accepted: true,
        state: Playing,
    };
    core.answers::<TransportCommandMethod>(id, &plays);
    // The answer is there, but not yet the notice that audio plays.
    core.opens(another(), true);
    assert_eq!(core.asked_for(), ["Stop", "load 0", "load 2"]);

    // Audio is silent as soon as core has asked for it, and not only when audio says so.
    let mut core = playing_at(1400);
    core.opens(Arc::new(made_by(&[])), true);
    assert_eq!(core.asked_for(), ["Stop", "load 0"]);
    core.opens(another(), true);
    assert_eq!(core.asked_for(), ["load 2"]);

    // Audio has not loaded the document before when the link ends, and it says so.
    let mut core = Alone::new(&[set_format()]);
    comes_back(&mut core, 1);
    core.link_ends();
    core.opens(another(), true);
    core.asked();
    comes_back(&mut core, 1);
    assert_eq!(core.asked_for(), ["Stop", "load 0", "load 2"]);

    // Audio that nobody has asked for anything has nothing to take away.
    let mut core = Alone::new(&[]);
    comes_back(&mut core, 1);
    core.opens(another(), true);
    assert_eq!(core.asked_for(), ["load 2"]);
}

#[test]
fn a_project_that_ends_audio_twice_is_not_loaded_again_by_itself() {
    let mut core = playing_at(1400);
    core.link_ends();
    comes_back(&mut core, 2);
    assert_eq!(core.asked_for(), ["Seek 1400", "Pause", "load 1"]);
    core.link_ends();
    core.asks(Play);
    core.told();
    comes_back(&mut core, 3);
    // Audio is there for the rest, and nothing waits for a load that does not come.
    assert_eq!(core.asked_for(), ["Seek 1400", "Pause"]);
    assert_eq!(core.told(), [KEPT_BACK, "Play: AUDIO_LOAD_ENDED"]);
    let error = core.core.engine.error.clone().unwrap();
    assert_eq!(json!(error.params), json!({"times":2}));
    core.asks(Play);
    core.asks(Seek);
    assert_eq!(core.told(), ["Play: AUDIO_LOAD_ENDED"]);
    assert_eq!(core.asked_for(), ["Seek 5"]);

    // Neither a change nor another link nor a third audio is a reason to try it again.
    says(&mut core, Paused, 1400, 3);
    core.told();
    core.records(add_track());
    core.records(set_format());
    assert_eq!(core.told(), NOTHING);
    assert_eq!(core.asked_for(), NOTHING);
    for epoch in [3, 4] {
        core.link_ends();
        core.asks(Play);
        core.told();
        comes_back(&mut core, epoch);
        let told = core.told();
        assert_eq!(told[0], KEPT_BACK);
        assert_eq!(told.last().unwrap(), "Play: AUDIO_LOAD_ENDED");
        let asked = core.asked_for();
        let is_place = |word: &String| word.starts_with("Seek") || word == "Pause";
        assert!(asked.iter().all(is_place), "{asked:?}");
    }

    // While the journal is opened once more core does not know of a project, and a Play waits.
    core.link_ends();
    let document = core.core.document().unwrap().clone();
    core.core.document = State::Opening(Default::default());
    comes_back(&mut core, 5);
    core.asks(Play);
    core.told();
    core.opens(document, false);
    assert_eq!(core.told(), ["Play: AUDIO_LOAD_ENDED", KEPT_BACK]);

    // Another document has ended nothing, and what core said was not of it.
    core.asked();
    core.opens(Arc::new(made_by(&[set_format(), add_track()])), true);
    assert_eq!(core.told()[0], "running");
    load(core.asked());
}

#[test]
fn only_ends_in_a_row_without_an_answer_to_a_load_of_the_document_count() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Between {
        Nothing,
        Loaded,
        Refused,
        /// The load has no answer after 10 s. It is still open.
        TooLong,
        AnotherDocument,
        AnotherFormat,
        /// The process lives on.
        LinkBroke,
    }
    use Between::*;
    for (between, is_loaded) in [
        (Nothing, false),
        (Loaded, true),
        (Refused, true),
        (TooLong, false),
        (AnotherDocument, true),
        (AnotherFormat, false),
        (LinkBroke, false),
    ] {
        let mut core = Alone::new(&[set_format()]);
        comes_back(&mut core, 1);
        core.link_ends();
        core.asked();
        comes_back(&mut core, 2);
        let mut asked = core.asked();
        let (id, _) = asked.pop().unwrap();
        for (id, _) in asked {
            let accepted = TransportResult {
                seq: 0,
                accepted: true,
                state: Stopped,
            };
            core.answers::<TransportCommandMethod>(id, &accepted);
        }
        match between {
            Nothing => {}
            Loaded => core.answers::<EngineLoadProjectMethod>(id, &Epoch { epoch: 2 }),
            Refused => {
                let error = app_error(ErrorCode::AudioOutputUnavailable, json!({}), "");
                let (id, error) = (Some(id), RpcError::application(error));
                core.hears_audio(Envelope::Error { id, error });
            }
            TooLong => core.pass(11 * SECOND),
            AnotherDocument => core.opens(Arc::new(made_by(&[set_format()])), true),
            AnotherFormat => core.records(set_format()),
            LinkBroke => {
                core.link_ends();
                core.asked();
                comes_back(&mut core, 2);
                // An end of the link alone does not count, and does not take the count away.
                load(core.asked());
            }
        }
        // Also after an answer a load is open again when this one ends.
        core.records(add_track());
        core.link_ends();
        core.asked();
        comes_back(&mut core, 3);
        let asked = core.asked_for();
        let has_load = asked.iter().any(|word| word.starts_with("load"));
        assert_eq!(has_load, is_loaded, "{between:?}: {asked:?}");
    }

    // A load of the document before says nothing of this one.
    let mut core = Alone::new(&[set_format()]);
    comes_back(&mut core, 1);
    core.opens(Arc::new(made_by(&[])), true);
    core.link_ends();
    core.asked();
    comes_back(&mut core, 2);
    core.records(set_format());
    core.link_ends();
    core.asked();
    comes_back(&mut core, 3);
    load(core.asked());
}

#[test]
fn the_whole_core_keeps_a_project_back_that_ends_audio_twice() {
    let (mut core, mut client) = Running::with(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    // The stand-in answers in order, so after this the first audio has answered to its loads too.
    let pause = audio::ask(&client, Pause);
    client.result::<TransportCommandMethod>(&pause, 5).unwrap();
    for epoch in 2..=4 {
        core.audio.stop();
        let options = Options {
            epoch,
            unanswered: vec![ENGINE_LOAD_PROJECT],
            ..Options::default()
        };
        core.audio = utai_stand_in_audio::start(core.run.clone(), options).unwrap();
        if epoch < 4 {
            until(|| !core.sent_to_audio().is_empty());
        }
    }
    until(|| core.engine_status().epoch == Some(4));
    let ended = ("AUDIO_LOAD_ENDED".to_owned(), json!({"times":2}));
    let error = core.engine_status().error.unwrap();
    assert_eq!((error.code, json!(error.params)), ended);
    let export = core.export(&client);
    assert_eq!(refusal(&mut client, &export), ended);
    assert_eq!(core.sent_to_audio(), []);
    // The user goes on.
    apply(&mut client, &gain(1.0));
    let play = audio::ask(&client, Play);
    assert_eq!(refusal(&mut client, &play), ended);
    assert_eq!(core.sent_to_audio(), []);
    core.end();
}

#[test]
fn the_whole_core_brings_the_sound_back() {
    let (mut core, mut client) = Running::with(&[set_format()]);
    let mut changed = audio::told(0, Playing, json!([])).unwrap().transport;
    // Core has not asked this audio for anything.
    (changed.seq, changed.frame) = (0, 500);
    core.audio.notify::<TransportStateChangedMethod>(&changed);
    let position = TransportPosition {
        epoch: 1,
        frame: 1400,
    };
    core.audio.notify::<TransportPositionMethod>(&position);
    while client.notice::<TransportStateChangedMethod>(5).state != Playing {}
    core.audio.stop();
    let status = client.notice::<EngineStatusMethod>(5);
    assert_eq!(status.state, EngineState::Restarting);
    let transport = |client: &mut Client| {
        let told = client.notice::<TransportStateChangedMethod>(5);
        (told.state, told.frame, told.epoch)
    };
    assert_eq!(transport(&mut client), (Paused, 1400, 1));
    let options = Options {
        epoch: 2,
        ..Options::default()
    };
    core.audio = utai_stand_in_audio::start(core.run.clone(), options).unwrap();
    let status = client.notice::<EngineStatusMethod>(5);
    assert_eq!(
        (status.state, status.epoch),
        (EngineState::Running, Some(2))
    );
    let words = core.asked_of_audio();
    let words: Vec<_> = words.iter().map(|word| &word[..4]).collect();
    assert_eq!(words, ["desc", "Seek", "Paus", "load"]);
    while transport(&mut client) != (Paused, 1400, 2) {}
    let restored = &core.root.logged("core.transportRestored")[0];
    assert_eq!(
        (&restored["frame"], &restored["state"]),
        (&json!(1400), &json!("paused"))
    );
    core.end();
}
