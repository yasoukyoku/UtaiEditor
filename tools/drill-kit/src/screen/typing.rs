// SPDX-License-Identifier: GPL-3.0-or-later
//! Types a word as a user of an input method does, into the target that is in front, and says what became of each key. It
//! goes on when the target shows the last key, never after a time alone: a key that comes too early is swallowed without
//! an error.
use crate::{
    keys::{Keyboard, Sink},
    methods::Language,
    window::{Counts, Stop},
};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_ESCAPE, VK_IME_ON, VK_RETURN, VK_SPACE,
};

/// For what an input method answers to a key.
pub const ANSWER: Duration = Duration::from_secs(2);
/// How often a key is pressed that does not do what it is pressed for.
pub const TRIES: u32 = 5;

/// What the keys go to.
pub trait Target {
    /// How long a key can take to show.
    const ARRIVAL: Duration;
    /// For the effect of a key that nothing ends, such as the text after a composition.
    const SETTLE: Duration = Duration::from_millis(300);
    /// Whether a key would go there now.
    fn ready(&self) -> Result<(), Stop>;
    fn counts(&mut self) -> Result<Counts, Stop>;
    /// Gives it a moment to handle its input.
    fn rest(&mut self);
}

/// What became of a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// It never arrived.
    Lost,
    /// It arrived as itself, past the input method.
    Raw,
    /// The input method took it.
    Taken,
}

/// What an attempt types, and the names (`sample`) of the texts that this must give.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    /// Turns the input method on. Pinyin has no such key.
    pub on: Option<u16>,
    pub letters: &'static [u8],
    pub confirm: &'static [u16],
    pub gives: &'static [&'static str],
}
impl Plan {
    /// With `space` the attempt also uses Space, which converts in Japanese and takes the first word in Chinese.
    pub fn new(language: Language, space: bool) -> Self {
        let (confirm, gives): (&[u16], &[&str]) = match (language, space) {
            (Language::Ja, false) => (&[VK_RETURN], &["kana"]),
            // The dictionary of the machine decides which word comes first.
            (Language::Ja, true) => (&[VK_SPACE, VK_RETURN], &["kana", "word"]),
            (Language::Zh, false) => (&[VK_RETURN], &["letters"]),
            (Language::Zh, true) => (&[VK_SPACE], &["word"]),
        };
        let (on, letters): (_, &[u8]) = match language {
            Language::Ja => (Some(VK_IME_ON), b"KATU"),
            Language::Zh => (None, b"NIHAO"),
        };
        Self {
            on,
            letters,
            confirm,
            gives,
        }
    }
}

/// The name of the text that came, if it is one that the letters make. Any other text stays out of the output.
pub fn sample(language: Language, text: &str) -> &'static str {
    match (language, text) {
        (_, "") => "none",
        (Language::Ja, "katu") | (Language::Zh, "nihao") => "letters",
        (Language::Ja, "\u{304B}\u{3064}") => "kana",
        // Words with this reading.
        (
            Language::Ja,
            "\u{52DD}\u{3064}" | "\u{4E14}\u{3064}" | "\u{514B}\u{3064}" | "\u{6D3B}" | "\u{5272}"
            | "\u{559D}" | "\u{30AB}\u{30C4}",
        )
        | (Language::Zh, "\u{4F60}\u{597D}") => "word",
        _ => "other",
    }
}

/// What the target saw of a plan.
#[derive(Debug, PartialEq, Eq)]
pub struct Word {
    /// How often the first letter was pressed until a composition began with it. If none began, nothing else was typed.
    pub first: Option<u32>,
    /// The keys after it that the input method did not take, although its composition ran.
    pub amiss: Vec<(u16, Fate)>,
    /// The key that was to end the composition was not pressed, because the composition had ended before it.
    pub ended_early: bool,
}
impl Word {
    /// Whether this is the word of the plan. The text alone does not tell: Pinyin gives the same letters back, also the
    /// first one that went past it.
    pub fn good(&self, plan: &Plan, sample: &str) -> bool {
        let typed = self.first.is_some() && self.amiss.is_empty() && !self.ended_early;
        typed && plan.gives.contains(&sample)
    }
    /// What the output says of the keys that went wrong.
    pub fn amiss_line(&self) -> Vec<String> {
        let keys = self.amiss.iter();
        keys.map(|(key, fate)| format!("0x{key:02X} {fate:?}"))
            .collect()
    }
}

pub struct Typist<S: Sink, T: Target> {
    keyboard: Keyboard<S>,
    pub target: T,
}
impl<S: Sink, T: Target> Typist<S, T> {
    pub fn new(sink: S, target: T) -> Self {
        Self {
            keyboard: Keyboard::new(sink),
            target,
        }
    }
    /// The number of keys that went down so far.
    pub fn sent(&self) -> u32 {
        self.keyboard.sent()
    }

    /// Lets the target work until `done` holds, and says whether it did within the limit.
    pub fn wait(&mut self, limit: Duration, done: impl Fn(Counts) -> bool) -> Result<bool, Stop> {
        let until = Instant::now() + limit;
        loop {
            // Asked before the counts, so that a slow answer still counts.
            let last = Instant::now() >= until;
            if done(self.target.counts()?) {
                return Ok(true);
            }
            if last {
                return Ok(false);
            }
            self.target.rest();
        }
    }

    pub fn press(&mut self, key: u16) -> Result<Fate, Stop> {
        self.press_together(&[key])
    }

    /// The first key goes down first and comes up last. They are lost if one of them is.
    pub fn press_together(&mut self, keys: &[u16]) -> Result<Fate, Stop> {
        let before = self.target.counts()?;
        self.target.ready()?;
        self.keyboard.press(keys).map_err(Stop::Failed)?;
        // A smaller number counts too: a page that was loaded again begins at 0.
        let arrived = |now: Counts| now.keys.wrapping_sub(before.keys) as usize >= keys.len();
        if !self.wait(T::ARRIVAL, arrived)? {
            return Ok(Fate::Lost);
        }
        let taken = self.target.counts()?.processed > before.processed;
        Ok(if taken { Fate::Taken } else { Fate::Raw })
    }

    /// Presses the keys together until they arrive, and says how often. With a key that changes nothing this shows that the
    /// target gets keys again.
    pub fn until_arrived(&mut self, keys: &[u16]) -> Result<u32, Stop> {
        for press in 1..=TRIES {
            if self.press_together(keys)? != Fate::Lost {
                return Ok(press);
            }
        }
        Err(Stop::Deaf)
    }

    /// Types the plan into the empty target and waits for the end of the composition.
    pub fn word(&mut self, plan: &Plan) -> Result<Word, Stop> {
        let mut word = Word {
            first: self.begin(plan)?,
            amiss: Vec::new(),
            ended_early: false,
        };
        if word.first.is_none() {
            return Ok(word);
        }
        for letter in &plan.letters[1..] {
            self.next(&mut word, (*letter).into())?;
        }
        for key in plan.confirm {
            // Without a composition the key would mean something else to the target, such as the commit of a lyric.
            if !self.target.counts()?.composing() {
                word.ended_early = true;
                break;
            }
            self.next(&mut word, *key)?;
            self.settle()?;
        }
        self.wait(ANSWER, |now| !now.composing())?;
        // So that nothing of this word is left for the next one.
        for _ in 0..TRIES {
            if !self.target.counts()?.composing() {
                break;
            }
            self.press(VK_ESCAPE)?;
            self.settle()?;
        }
        self.settle()?;
        Ok(word)
    }
    /// That the input method is ready shows only in a composition that begins with the first letter.
    fn begin(&mut self, plan: &Plan) -> Result<Option<u32>, Stop> {
        for press in 1..=TRIES {
            if let Some(on) = plan.on {
                self.press(on)?;
            }
            let limit = match self.press(plan.letters[0].into())? {
                // The letter stands in the target now.
                Fate::Raw => {
                    self.until_arrived(&[VK_BACK])?;
                    continue;
                }
                Fate::Taken => ANSWER,
                // Its composition can show all the same. Pressed again, the letter would stand in it twice.
                Fate::Lost => Duration::ZERO,
            };
            if self.wait(limit, Counts::composing)? {
                return Ok(Some(press));
            }
        }
        Ok(None)
    }
    fn next(&mut self, word: &mut Word, key: u16) -> Result<(), Stop> {
        let fate = self.press(key)?;
        if fate != Fate::Taken {
            word.amiss.push((key, fate));
        }
        Ok(())
    }
    pub fn settle(&mut self) -> Result<(), Stop> {
        self.wait(T::SETTLE, |_| false).map(|_| ())
    }
}

/// A target with an input method that a test makes up. It takes the strokes too, so no key leaves the test.
#[cfg(test)]
pub mod made_up {
    use super::*;
    use crate::{Failure, keys::Stroke};
    use std::{cell::RefCell, rc::Rc};

    #[derive(Default)]
    pub struct State {
        pub counts: Counts,
        /// The keys that went down, those that did not arrive included.
        pub pressed: Vec<u16>,
        pub down: Vec<u16>,
        /// The input method is on for these keys and after; the ones before go past it. Counted from 1.
        pub on_from: usize,
        /// The keys that do not arrive.
        pub lost: Vec<usize>,
        /// The keys that the input method takes without a word to the target.
        pub unseen: Vec<usize>,
        /// The composition ends by itself after this key.
        pub ends_at: usize,
        pub behind: bool,
        pub text: String,
        /// The letters of the composition.
        pub letters: String,
        /// The target is a page: how often it commits at an Enter, which the input method took or did not take.
        pub handler: Option<fn(bool) -> u32>,
        pub attempt: u32,
        pub commits: u32,
        /// What core logged of the commits.
        pub core: Vec<u32>,
    }
    #[derive(Clone, Default)]
    pub struct MadeUp(pub Rc<RefCell<State>>);
    impl Sink for MadeUp {
        fn send(&mut self, strokes: &[Stroke]) -> Result<(), (usize, Failure)> {
            let mut state = self.0.borrow_mut();
            for stroke in strokes {
                if stroke.up {
                    state.down.retain(|key| *key != stroke.key);
                } else {
                    state.down.push(stroke.key);
                    state.key(stroke.key);
                }
            }
            Ok(())
        }
    }
    impl State {
        fn key(&mut self, key: u16) {
            self.pressed.push(key);
            let number = self.pressed.len();
            if self.lost.contains(&number) {
                return;
            }
            let letter = u8::try_from(key).ok().filter(u8::is_ascii_uppercase);
            let composing = self.counts.composing();
            if !self.unseen.contains(&number) {
                self.counts.keys += 1;
                if composing || (letter.is_some() && number >= self.on_from) {
                    self.counts.processed += 1;
                }
            }
            match (letter, key) {
                (Some(letter), _) if number >= self.on_from => {
                    if !composing {
                        self.counts.started += 1;
                    }
                    self.letters.push(letter.to_ascii_lowercase().into());
                    if number == self.ends_at {
                        self.end(false);
                    }
                }
                (Some(letter), _) => self.text.push(letter.to_ascii_lowercase().into()),
                (_, VK_RETURN) => {
                    if composing {
                        self.end(false);
                    }
                    for _ in 0..self.handler.map_or(0, |handler| handler(composing)) {
                        self.commits += 1;
                        self.core.push(self.attempt * 100 + self.commits);
                    }
                }
                (_, VK_SPACE) if composing && self.letters.starts_with('n') => self.end(true),
                (_, VK_ESCAPE) if composing => {
                    self.letters.clear();
                    self.end(false);
                }
                // The next attempt of a page, which counts its keys on.
                (_, VK_ESCAPE) => {
                    self.attempt += 1;
                    self.commits = 0;
                    self.text.clear();
                    self.counts = Counts {
                        keys: self.counts.keys,
                        ..Counts::default()
                    };
                }
                (_, VK_BACK) => {
                    self.text.pop();
                }
                _ => {}
            }
        }
        fn end(&mut self, word: bool) {
            self.counts.ended += 1;
            let letters = std::mem::take(&mut self.letters);
            self.text += match (letters.as_str(), word) {
                ("katu", _) => "\u{304B}\u{3064}",
                ("nihao", true) => "\u{4F60}\u{597D}",
                (letters, _) => letters,
            };
        }
    }
    impl Target for MadeUp {
        const ARRIVAL: Duration = Duration::from_millis(50);
        // Its keys take effect before they return.
        const SETTLE: Duration = Duration::from_millis(5);
        fn ready(&self) -> Result<(), Stop> {
            if self.0.borrow().behind {
                return Err(Stop::Behind("made up".into()));
            }
            Ok(())
        }
        fn counts(&mut self) -> Result<Counts, Stop> {
            Ok(self.0.borrow().counts)
        }
        fn rest(&mut self) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        made_up::{MadeUp, State},
        *,
    };
    use std::{cell::RefCell, rc::Rc};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_HOME, VK_MENU};

    /// Types one word with an input method of this kind: what came of it, whether it is good, and the keys.
    fn typed(language: Language, space: bool, state: State) -> (Word, bool, Vec<u16>) {
        let made = MadeUp(Rc::new(RefCell::new(state)));
        let mut typist = Typist::new(made.clone(), made.clone());
        let plan = Plan::new(language, space);
        let word = typist.word(&plan).unwrap();
        let state = made.0.borrow();
        assert!(state.down.is_empty(), "a key stayed down");
        assert!(!state.counts.composing(), "a composition was left");
        let good = word.good(&plan, sample(language, &state.text));
        (word, good, state.pressed.clone())
    }
    fn whole() -> Word {
        Word {
            first: Some(1),
            amiss: vec![],
            ended_early: false,
        }
    }

    #[test]
    fn each_plan_gives_its_word() {
        for (language, space, keys) in [
            (
                Language::Ja,
                false,
                &[0x16, 0x4B, 0x41, 0x54, 0x55, 0x0D][..],
            ),
            (
                Language::Ja,
                true,
                &[0x16, 0x4B, 0x41, 0x54, 0x55, 0x20, 0x0D],
            ),
            (Language::Zh, false, &[0x4E, 0x49, 0x48, 0x41, 0x4F, 0x0D]),
            (Language::Zh, true, &[0x4E, 0x49, 0x48, 0x41, 0x4F, 0x20]),
        ] {
            let typed = typed(language, space, State::default());
            assert_eq!(typed, (whole(), true, keys.to_vec()), "{language:?}");
        }
    }

    /// The input method is on from the second key on: the text would be right, but its first letter went past it.
    #[test]
    fn a_word_begins_only_when_a_composition_began_with_its_first_letter() {
        let late = State {
            on_from: 2,
            ..State::default()
        };
        let (word, good, keys) = typed(Language::Zh, false, late);
        assert_eq!((word.first, good), (Some(2), true));
        assert_eq!(keys[..4], [0x4E, VK_BACK, 0x4E, 0x49]);

        let swallowed = State {
            lost: vec![1],
            ..State::default()
        };
        let (word, good, keys) = typed(Language::Zh, true, swallowed);
        assert_eq!((word.first, good), (Some(2), true));
        assert_eq!(keys[..3], [0x4E, 0x4E, 0x49]);
    }

    #[test]
    fn a_composition_counts_also_if_its_key_did_not_show() {
        let unseen = State {
            unseen: vec![1],
            ..State::default()
        };
        let (word, good, keys) = typed(Language::Zh, false, unseen);
        assert_eq!((word, good), (whole(), true));
        assert_eq!(keys[..2], [0x4E, 0x49]);
    }

    #[test]
    fn the_key_that_ends_a_composition_is_not_pressed_without_one() {
        let ended = State {
            ends_at: 5,
            ..State::default()
        };
        let (word, good, keys) = typed(Language::Zh, false, ended);
        // The text and the keys before it are right.
        let expected = Word {
            ended_early: true,
            ..whole()
        };
        assert_eq!((word, good), (expected, false));
        assert!(!keys.contains(&VK_RETURN));
    }

    #[test]
    fn a_word_that_lost_a_key_is_not_good() {
        for (lost, key) in [(3, 0x48), (6, VK_RETURN)] {
            let state = State {
                lost: vec![lost],
                ..State::default()
            };
            let (word, good, _) = typed(Language::Zh, false, state);
            assert_eq!(word.amiss, [(key, Fate::Lost)]);
            assert!(!good, "{key:#x}");
        }
    }

    #[test]
    fn without_a_composition_only_the_first_letter_is_typed() {
        let off = State {
            on_from: usize::MAX,
            ..State::default()
        };
        let (word, good, keys) = typed(Language::Zh, false, off);
        assert_eq!((word.first, good), (None, false));
        assert_eq!(keys, [0x4E, VK_BACK].repeat(TRIES as usize));
    }

    /// The same text counts only if the input method had each of its keys.
    #[test]
    fn a_word_is_good_only_with_its_text_and_all_its_keys() {
        let plan = Plan::new(Language::Zh, false);
        assert!(whole().good(&plan, "letters"));
        for text in ["other", "none", "word", "kana"] {
            assert!(!whole().good(&plan, text), "{text}");
        }
        let raw = Word {
            amiss: vec![(0x49, Fate::Raw)],
            ..whole()
        };
        let never = Word {
            first: None,
            ..whole()
        };
        assert!(!raw.good(&plan, "letters") && !never.good(&plan, "letters"));
    }

    #[test]
    fn a_key_is_pressed_until_it_arrives_but_not_for_ever() {
        for (lost, presses) in [
            (vec![], Ok(1)),
            (vec![1], Ok(2)),
            (vec![1, 2, 3, 4, 5], Err(Stop::Deaf)),
        ] {
            let made = MadeUp(Rc::new(RefCell::new(State {
                lost,
                ..State::default()
            })));
            let mut typist = Typist::new(made.clone(), made);
            assert_eq!(typist.until_arrived(&[VK_HOME]), presses);
        }
    }

    /// Key 1 is Alt and key 2 the letter. Alt alone is not the shortcut, so both are pressed again.
    #[test]
    fn keys_that_belong_together_arrive_together() {
        let made = MadeUp(Rc::new(RefCell::new(State {
            lost: vec![2],
            ..State::default()
        })));
        let mut typist = Typist::new(made.clone(), made.clone());
        assert_eq!(typist.until_arrived(&[VK_MENU, 0x51]), Ok(2));
        let state = made.0.borrow();
        assert_eq!(state.pressed, [VK_MENU, 0x51, VK_MENU, 0x51]);
        assert!(state.down.is_empty());
    }

    #[test]
    fn no_key_is_sent_to_a_target_that_is_not_in_front() {
        for language in [Language::Ja, Language::Zh] {
            let made = MadeUp::default();
            made.0.borrow_mut().behind = true;
            let mut typist = Typist::new(made.clone(), made.clone());
            let ended = typist.word(&Plan::new(language, false));
            assert_eq!(ended, Err(Stop::Behind("made up".into())));
            assert_eq!(typist.sent(), 0);
            assert!(made.0.borrow().pressed.is_empty());
        }
    }

    #[test]
    fn only_the_fixed_samples_have_a_name() {
        for (language, text, name) in [
            (Language::Ja, "", "none"),
            (Language::Ja, "katu", "letters"),
            (Language::Ja, "\u{304B}\u{3064}", "kana"),
            (Language::Ja, "\u{52DD}\u{3064}", "word"),
            (Language::Ja, "\u{4F60}\u{597D}", "other"),
            (Language::Zh, "nihao", "letters"),
            (Language::Zh, "\u{4F60}\u{597D}", "word"),
            (Language::Zh, "ihao", "other"),
        ] {
            assert_eq!(sample(language, text), name, "{text}");
        }
    }
}
