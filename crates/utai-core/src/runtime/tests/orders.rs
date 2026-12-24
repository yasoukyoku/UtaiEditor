// SPDX-License-Identifier: GPL-3.0-or-later
//! All orders of ends, restarts, Stops and loads up to a length. In none of them is there a sound that the user did not ask
//! for, and each of them ends with an audio that works and a window that knows it.
use super::{alone::Alone, *};
use Happens::*;
use TransportState::{Held, Paused, Playing, Stopped};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Happens {
    /// The user, in the window.
    Play,
    Pause,
    Stop,
    Seek,
    /// The user, in the report window. The guardian tells audio, or the audio that comes next.
    StopInReport,
    /// Audio lives on.
    LinkBreaks,
    AudioEnds,
    /// Audio is there again, with a new process if the last one has ended.
    Links,
    /// A new process that ends again when it has taken so many requests of core.
    LinksAndEnds(u8),
    /// What audio says from now on reaches core after the next event.
    TalksLate,
    Loads,
    RefusesToLoad,
    AnotherDocument,
    /// Longer than each limit of core but the thirty seconds after which it no longer says that audio comes back.
    TimePasses,
}
const ALL: [Happens; 16] = [
    Play,
    Pause,
    Stop,
    Seek,
    StopInReport,
    LinkBreaks,
    AudioEnds,
    Links,
    LinksAndEnds(1),
    LinksAndEnds(2),
    LinksAndEnds(3),
    TalksLate,
    Loads,
    RefusesToLoad,
    AnotherDocument,
    TimePasses,
];

/// The transport of the real audio, without a thread and without a sound.
struct Audio {
    epoch: u32,
    state: TransportState,
    frame: i64,
    play_start: i64,
    seq: u64,
    stops: u32,
    /// The revision of its project, or 0. No two documents of the test have one in common.
    project: u64,
    loads: VecDeque<(Id, u64)>,
    /// Where core has to bring it before the first project.
    place: Option<(TransportState, i64)>,
}
impl Audio {
    fn transport(&self) -> TransportChanged {
        let mut changed = audio::told(0, self.state.clone(), json!([]))
            .unwrap()
            .transport;
        changed.seq = self.seq;
        changed.frame = self.frame;
        changed.epoch = self.epoch;
        changed.stops = self.stops;
        changed
    }
    fn stop(&mut self) {
        self.state = Stopped;
        self.frame = self.play_start;
    }
    fn carries_out(&mut self, command: &TransportCommand) -> bool {
        match command.op {
            TransportOp::Play if command.stops.is_some_and(|stops| stops < self.stops) => {
                return false;
            }
            TransportOp::Play => {
                self.play_start = self.frame;
                self.state = Playing;
            }
            TransportOp::Pause => self.state = Paused,
            TransportOp::Stop => self.stop(),
            TransportOp::Seek => self.frame = command.frame.unwrap(),
            TransportOp::SetLoop => unreachable!(),
        }
        self.seq = command.seq;
        true
    }
}

struct Asked {
    op: TransportOp,
    /// Whether the user has taken it back.
    is_over: bool,
    /// How much the window had been sent when audio began to play for it.
    carried_out: Option<u64>,
}

struct Scene<'a> {
    alone: Alone,
    /// The number of the first message to the window.
    first: u64,
    documents: &'a [Arc<Document>],
    document: usize,
    audio: Option<Audio>,
    epoch: u32,
    is_linked: bool,
    /// How many requests audio takes before it ends.
    takes: Option<u8>,
    is_late: bool,
    /// What audio has said and core has not heard.
    said: Vec<Envelope>,
    /// How often the user has pressed Stop in the report window.
    stops: u32,
    /// Whether the user wants to hear something.
    wants_sound: bool,
    asked: Vec<Asked>,
    has_refused: bool,
}
impl Scene<'_> {
    fn can(&self, happens: Happens) -> bool {
        match happens {
            LinkBreaks => self.is_linked,
            TalksLate => self.is_linked && !self.is_late,
            AudioEnds => self.audio.is_some(),
            Links => !self.is_linked,
            LinksAndEnds(_) => !self.is_linked && self.audio.is_none(),
            Loads | RefusesToLoad => self
                .audio
                .as_ref()
                .is_some_and(|audio| !audio.loads.is_empty()),
            _ => true,
        }
    }
    fn goes_on(&mut self, happens: Happens) {
        let is_late = std::mem::take(&mut self.is_late);
        if let Some(audio) = self.audio.as_mut().filter(|audio| audio.state == Playing) {
            audio.frame += 100;
            let position = TransportPosition {
                epoch: audio.epoch,
                frame: audio.frame,
            };
            if self.is_linked {
                self.says::<TransportPositionMethod>(&position);
            }
        }
        match happens {
            Play => self.asks(TransportOp::Play),
            Pause => self.asks(TransportOp::Pause),
            Stop => self.asks(TransportOp::Stop),
            Seek => self.asks(TransportOp::Seek),
            StopInReport => {
                self.stops += 1;
                // Before core has heard of audio for the first time nobody can say which came first, the Play or this.
                if self.alone.core.stops.is_some() {
                    self.takes_back();
                }
                if let Some(audio) = &mut self.audio {
                    audio.stops = self.stops;
                    audio.stop();
                    self.tells_state();
                }
            }
            LinkBreaks => self.link_ends(),
            AudioEnds => self.audio_ends(),
            Links => self.links(None),
            LinksAndEnds(after) => self.links(Some(after)),
            TalksLate => {}
            Loads => {
                let audio = self.audio.as_mut().unwrap();
                let (id, project) = audio.loads.pop_front().unwrap();
                audio.project = project;
                let result = json!(Epoch { epoch: audio.epoch });
                self.said.push(Envelope::Response { id, result });
            }
            RefusesToLoad => {
                self.has_refused = true;
                let audio = self.audio.as_mut().unwrap();
                let (id, _) = audio.loads.pop_front().unwrap();
                let error = app_error(ErrorCode::AudioOutputUnavailable, json!({}), "");
                let (id, error) = (Some(id), RpcError::application(error));
                self.said.push(Envelope::Error { id, error });
            }
            AnotherDocument => {
                self.document += 1;
                self.takes_back();
                if let Some(audio) = &mut self.audio {
                    audio.place = None;
                }
                let document = self.documents[self.document].clone();
                self.alone.opens(document, true);
            }
            TimePasses => {
                let is_alone = !self.is_linked;
                if let Some(audio) = &mut self.audio
                    && audio.state == Playing
                    && is_alone
                {
                    audio.state = Held;
                }
                self.alone.pass(Duration::from_secs(11));
            }
        }
        self.talk(is_late);
        self.talk(false);
        self.takes = None;
        self.is_late = happens == TalksLate;
        self.look();
    }
    fn asks(&mut self, op: TransportOp) {
        if matches!(op, TransportOp::Stop | TransportOp::Pause) {
            self.takes_back();
        }
        let frame = match op {
            TransportOp::Seek => Some(7000),
            // Audio does not read it with a Play, so it can say which one this is.
            TransportOp::Play => Some(self.asked.len() as i64),
            _ => None,
        };
        self.asked.push(Asked {
            op: op.clone(),
            is_over: false,
            carried_out: None,
        });
        let known = self.alone.core.shown_transport();
        self.alone
            .asks_with(op, frame, known.map(|last| last.stops));
    }
    /// The user wants silence, or another document.
    fn takes_back(&mut self) {
        self.wants_sound = false;
        for asked in &mut self.asked {
            asked.is_over = true;
        }
    }
    fn links(&mut self, takes: Option<u8>) {
        if self.audio.is_none() {
            self.epoch += 1;
            // Without a project core has nothing to compare, and begins at the beginning with the next link.
            let has_project = self.documents[self.document].revision() != 0;
            let last = self.alone.core.shown_transport();
            let last = last.filter(|_| has_project);
            self.audio = Some(Audio {
                epoch: self.epoch,
                state: Stopped,
                frame: 0,
                play_start: 0,
                seq: 0,
                stops: self.stops,
                project: 0,
                loads: VecDeque::new(),
                place: last.map(|last| {
                    if last.stops < self.stops {
                        (Stopped, 0)
                    } else {
                        (last.state, last.frame)
                    }
                }),
            });
        }
        self.is_linked = true;
        self.takes = takes;
        self.alone.links_in_silence();
    }
    fn link_ends(&mut self) {
        self.is_linked = false;
        self.said.clear();
        if !self.alone.has_let_audio_go() {
            // The next link is the same one, and must not bring what this one has lost.
            self.alone.asks_audio();
        }
        self.alone.link_ends();
    }
    fn audio_ends(&mut self) {
        self.audio = None;
        self.takes = None;
        self.wants_sound = false;
        // What audio has said and core has not heard comes between the word of the guardian and the end of the link.
        let link_first = self.is_linked && self.said.is_empty();
        if link_first {
            self.link_ends();
        }
        self.alone.audio_ended(json!({}));
        if self.is_linked {
            self.core_hears();
            self.link_ends();
        }
    }
    fn says<M: Method>(&mut self, params: &M::Params) {
        self.said.push(Envelope::Notification {
            method: M::NAME.into(),
            params: json!(params),
        });
    }
    fn tells_state(&mut self) {
        if let Some(audio) = &self.audio
            && self.is_linked
        {
            self.says::<TransportStateChangedMethod>(&audio.transport());
        }
    }
    fn core_hears(&mut self) {
        for message in std::mem::take(&mut self.said) {
            self.alone.hears_audio(message);
        }
    }
    /// Audio takes what core asks for, and core hears what audio says, unless that comes late.
    fn talk(&mut self, is_late: bool) {
        loop {
            if !self.is_linked {
                return;
            }
            if self.alone.has_let_audio_go() {
                return self.link_ends();
            }
            let requests = self.alone.asks_audio();
            if requests.is_empty() && (is_late || self.said.is_empty()) {
                return;
            }
            for request in requests {
                if self.takes == Some(0) {
                    return self.audio_ends();
                }
                self.takes = self.takes.map(|takes| takes - 1);
                self.audio_takes(request);
            }
            if self.takes == Some(0) {
                self.core_hears();
                return self.audio_ends();
            }
            if !is_late {
                self.core_hears();
            }
        }
    }
    fn audio_takes(&mut self, request: Envelope) {
        let Envelope::Request { id, method, params } = request else {
            panic!("{request:?}");
        };
        let audio = self.audio.as_mut().unwrap();
        match method.as_str() {
            ENGINE_DESCRIBE => {
                let mut said = audio::told(audio.project, Stopped, json!([])).unwrap();
                said.epoch = audio.epoch;
                said.transport = audio.transport();
                let result = json!(said);
                self.said.push(Envelope::Response { id, result });
            }
            ENGINE_LOAD_PROJECT => {
                let project: LoadProject = decode(params);
                if let Some(place) = audio.place.take() {
                    assert_eq!((audio.state.clone(), audio.frame), place);
                }
                audio.loads.push_back((id, project.revision));
            }
            TRANSPORT_COMMAND => {
                let command: TransportCommand = decode(params);
                let accepted = audio.carries_out(&command);
                let result = TransportResult {
                    seq: command.seq,
                    accepted,
                    state: audio.state.clone(),
                };
                if accepted && command.op == TransportOp::Play {
                    let asked = &mut self.asked[command.frame.unwrap() as usize];
                    assert!(!asked.is_over, "audio plays what the user has taken back");
                    assert!(asked.carried_out.is_none(), "audio plays twice");
                    asked.carried_out = Some(self.alone.next_to_window());
                    self.wants_sound = true;
                }
                let result = json!(result);
                self.said.push(Envelope::Response { id, result });
                if accepted {
                    self.tells_state();
                }
            }
            other => panic!("{other}"),
        }
    }
    /// What is true after each event.
    fn look(&self) {
        let core = &self.alone.core;
        let shown = core.shown_transport();
        if !core.described {
            assert_ne!(core.engine.state, EngineState::Running);
            let is_at_rest = |shown: TransportChanged| matches!(shown.state, Paused | Stopped);
            assert!(shown.is_none_or(is_at_rest));
            return;
        }
        let audio = self.audio.as_ref().unwrap();
        if audio.state == Playing {
            assert!(
                self.wants_sound,
                "audio plays what the user did not ask for"
            );
            let ours = [0, self.documents[self.document].revision()];
            assert!(
                ours.contains(&audio.project),
                "audio plays another document"
            );
        }
        if core.engine.state != EngineState::Running {
            assert!(!audio.loads.is_empty(), "nothing says that audio runs");
        }
        if self.said.is_empty() {
            let shown = shown.unwrap();
            let mut transport = audio.transport();
            if transport.state == Playing {
                // The windows know where it began.
                transport.frame = shown.frame;
            }
            assert_eq!(shown, transport);
        }
    }
    /// Audio comes back and does what it is asked for. Then all is well.
    fn ends_well(mut self) -> Alone {
        let works = |scene: &mut Self| {
            while let Some(next) = [Links, Loads].into_iter().find(|next| scene.can(*next)) {
                scene.goes_on(next);
            }
        };
        works(&mut self);
        self.goes_on(TimePasses);
        works(&mut self);
        let audio = self.audio.as_ref().unwrap();
        let core = &self.alone.core;
        assert_eq!(core.engine.state, EngineState::Running);
        if core.engine.error.is_none() {
            assert_eq!(audio.project, self.documents[self.document].revision());
        } else {
            assert!(self.has_refused);
        }
        assert!(core.pending.is_empty());
        let (status, transport) = (core.engine.clone(), core.shown_transport());

        let (mut told, mut answers) = ((None, None), BTreeMap::new());
        let heard = self.alone.window_hears();
        for (at, message) in heard.skip_while(|(at, _)| *at < self.first) {
            let (id, error) = match message {
                Envelope::Notification { method, params } => {
                    match method.as_str() {
                        ENGINE_STATUS => told.0 = Some(decode(params)),
                        TRANSPORT_STATE_CHANGED => told.1 = Some(decode(params)),
                        _ => {}
                    }
                    continue;
                }
                Envelope::Response { id, .. } => (id, false),
                Envelope::Error { id, .. } => (id.unwrap(), true),
                other => panic!("{other:?}"),
            };
            let before = answers.insert(id, (error, at));
            assert!(before.is_none(), "two answers");
        }
        assert_eq!(told, (Some(status), transport));
        assert_eq!(answers.len(), self.asked.len());
        for (asked, (error, at)) in self.asked.iter().zip(answers.into_values()) {
            let too_late = asked
                .carried_out
                .is_some_and(|carried_out| carried_out > at);
            assert!(!(error && too_late), "{:?} after its error", asked.op);
        }
        self.alone
    }
}

/// Tells in which order a test has failed.
struct Order<'a>(&'a [Happens]);
impl Drop for Order<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!("in this order: {:?}", self.0);
        }
    }
}

/// A document of this revision that can sound.
fn sounds(revision: u32) -> Arc<Document> {
    let gains = (2..revision).map(|count| gain(f64::from(count)));
    let commands = [set_format(), add_track()].into_iter().chain(gains);
    Arc::new(made_by(&commands.collect::<Vec<_>>()))
}
/// Runs all orders of up to so many events after the `first` ones, which happen to this document.
fn try_all(document: Arc<Document>, first: &[Happens], length: usize) {
    // The revision of a document says nothing of how old it is.
    let mut documents = vec![document];
    documents.extend([7, 3, 9, 2, 6, 4, 8].map(sounds));
    let mut alone = Alone::new(&[]);
    let mut orders = vec![first.to_vec()];
    let mut count = 0;
    while let Some(events) = orders.pop() {
        let _order = Order(&events);
        let mut scene = Scene {
            first: alone.next_to_window(),
            alone: alone.again(documents[0].clone()),
            documents: &documents,
            document: 0,
            audio: None,
            epoch: 0,
            is_linked: false,
            takes: None,
            is_late: false,
            said: vec![],
            stops: 0,
            wants_sound: false,
            asked: vec![],
            has_refused: false,
        };
        for happens in &events {
            scene.goes_on(*happens);
        }
        if events.len() < first.len() + length {
            let next = ALL.into_iter().filter(|next| scene.can(*next));
            orders.extend(next.map(|next| [&events[..], &[next]].concat()));
        }
        alone = scene.ends_well();
        count += 1;
    }
    println!("{count} orders after {first:?}");
}

#[test]
fn no_order_of_events_after_the_start_gives_a_sound_that_the_user_did_not_ask_for() {
    try_all(sounds(5), &[], 3);
}
#[test]
fn no_order_of_events_during_the_first_load_gives_a_sound_that_the_user_did_not_ask_for() {
    try_all(sounds(5), &[Links], 3);
}
#[test]
fn no_order_of_events_while_it_plays_gives_a_sound_that_the_user_did_not_ask_for() {
    try_all(sounds(5), &[Links, Loads, Play], 3);
}
#[test]
fn no_order_of_events_while_silence_plays_gives_a_sound_that_the_user_did_not_ask_for() {
    let has_no_format = Arc::new(made_by(&[]));
    try_all(has_no_format, &[Links, Play], 3);
}
#[test]
fn no_order_of_events_while_a_play_waits_gives_a_sound_that_the_user_did_not_ask_for() {
    try_all(sounds(5), &[Links, Loads, Play, AudioEnds, Play], 3);
}
