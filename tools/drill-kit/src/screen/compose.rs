// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether keys that a program sends give the word that they stand for: typed into a window of our own, where no web
//! engine is involved, with the input method that we ask for.
use crate::{
    End, Verdict,
    facts::{self, Fact},
    guard::{self, Permit},
    keys::{Injected, Sink},
    methods::{Active, Language, Methods},
    typing::{ANSWER, Plan, Target as _, Typist, Word, sample},
    window::{Counts, Field, Front, Mode, Stop, pump},
};
use serde_json::{Value, json};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_HOME;

const ATTEMPTS: u32 = 20;

pub fn run(machine: &str, language: Language, print: &mut dyn FnMut(Value)) -> End {
    let permit = match guard::permit(machine) {
        Ok(permit) => permit,
        Err(refusal) => return (Verdict::CouldNotBegin, refusal.reason()),
    };
    let facts = facts::judge(&facts::see(None), &[language]);
    for fact in &facts {
        print(fact.line());
    }
    if let Some(end) = refusal(&facts) {
        return end;
    }
    let (methods, field) = match Methods::new().and_then(|it| Ok((it, Field::show(&permit)?))) {
        Ok(made) => made,
        Err(failure) => return (Verdict::CouldNotBegin, failure.to_string()),
    };
    let input = Injected::new(&permit);
    let front = field.front(&permit);
    if let Err(stop) = front.come(&input, || field.ready()) {
        return stopped(&stop);
    }
    let fact = prepare(&permit, &methods, front, language);
    print(fact.line());
    if fact.good != Some(true) {
        let reason = "the input method did not become active";
        return (Verdict::CouldNotJudge, reason.into());
    }
    let mut typist = Typist::new(input, field);
    let mut good = Vec::new();
    for number in 1..=ATTEMPTS {
        let plan = Plan::new(language, number.is_multiple_of(2));
        let (before, sent) = (Counts::now(), typist.sent());
        let mut seen = Seen::default();
        let ended = attempt(&mut typist, &plan, &mut seen);
        let text = typist.target.text();
        let sample = sample(language, &text);
        let right = seen
            .word
            .as_ref()
            .is_some_and(|word| word.good(&plan, sample));
        let counts = Counts::now().since(before);
        let mut line = seen.line();
        line["attempt"] = number.into();
        line["good"] = right.into();
        line["language"] = language.name().into();
        line["profile"] = methods.active().line(language);
        line["compositions"] = json!({"started": counts.started, "ended": counts.ended});
        line["keys"] = json!({
            "sent": typist.sent() - sent,
            "arrived": counts.keys,
            "processed": counts.processed,
        });
        line["text"] = json!({"length": text.encode_utf16().count(), "sample": sample});
        print(line);
        if let Err(stop) = ended {
            return stopped(&stop);
        }
        good.push(right);
    }
    verdict(&good)
}

/// Nothing is typed unless every fact is good. One that could not be read is not good.
pub fn refusal(facts: &[Fact]) -> Option<End> {
    let (verdict, reason) = facts::verdict(facts);
    (verdict != Verdict::Pass).then_some((Verdict::CouldNotBegin, reason))
}

pub fn stopped(stop: &Stop) -> End {
    let reason = match stop {
        Stop::Behind(class) => format!("a window of the class {class:?} was in front"),
        Stop::NoFocus => "the window was in front, but its field did not have the focus".into(),
        Stop::KeptFocus => "the window was in front, but the focus did not leave its field".into(),
        Stop::Deaf => "the window was in front, but no key arrived in it".into(),
        Stop::Failed(failure) => failure.to_string(),
        Stop::Page(reason) => format!("the page could not be read: {reason}"),
    };
    (Verdict::CouldNotJudge, reason)
}

fn verdict(attempts: &[bool]) -> End {
    let good = attempts.iter().filter(|good| **good).count();
    let verdict = if good == attempts.len() {
        Verdict::Pass
    } else {
        Verdict::Finding
    };
    let all = attempts.len();
    (
        verdict,
        format!("{good} of {all} attempts gave their word with all their keys"),
    )
}

/// Asks for the input method and waits until Windows names it as the active one. Keys are typed only then.
pub fn prepare(permit: &Permit, methods: &Methods, front: Front, language: Language) -> Fact {
    let mut line = json!({"language": language.name()});
    match front.request_language(language.id()) {
        Ok(()) => {
            line["changed"] = pump(ANSWER, || front.language() == language.id()).into();
        }
        Err(error) => line["error"] = error.into(),
    }
    let code = methods.activate(permit, language);
    line["hresult"] = format!("0x{code:08X}").into();
    let mut active = methods.active();
    pump(ANSWER, || {
        active = methods.active();
        active.is(language)
    });
    line["profile"] = active.line(language);
    line["inputLanguage"] = format!("0x{:04X}", front.language()).into();
    Fact::new("active", Some(may_type(code, &active, language)), line)
}

/// `activated` is what `Methods::activate` gave: 1 is no error there, but means that the user has not enabled the input
/// method.
fn may_type(activated: i32, active: &Active, language: Language) -> bool {
    activated == 0 && active.is(language)
}

/// What one attempt saw, as far as it came.
#[derive(Default)]
struct Seen {
    /// How often Home was pressed until one arrived: after the attempt before, and after the field was emptied.
    after_attempt: Option<u32>,
    after_clear: Option<u32>,
    /// Right before the first key of the word, which for Japanese is the one that turns the input method on.
    mode: Option<Mode>,
    word: Option<Word>,
}
impl Seen {
    fn line(&self) -> Value {
        let conversion = self.mode.and_then(|mode| mode.conversion);
        json!({
            "open": self.mode.map(|mode| mode.open),
            "conversion": conversion.map(|mode| format!("0x{mode:04X}")),
            "presses": {
                "afterAttempt": self.after_attempt,
                "afterClear": self.after_clear,
                "first": self.word.as_ref().and_then(|word| word.first),
            },
            "amiss": self.word.as_ref().map(Word::amiss_line),
            "endedEarly": self.word.as_ref().map(|word| word.ended_early),
        })
    }
}

/// Empties the field and types the plan. Windows 11 swallows a key now and then right after an attempt, so Home, which
/// changes nothing in the field, is pressed until one arrives: before the field is emptied and after it, to tell which of
/// the two costs a key.
fn attempt<S: Sink>(
    typist: &mut Typist<S, Field>,
    plan: &Plan,
    seen: &mut Seen,
) -> Result<(), Stop> {
    seen.after_attempt = Some(typist.until_arrived(&[VK_HOME])?);
    typist.target.clear();
    seen.after_clear = Some(typist.until_arrived(&[VK_HOME])?);
    seen.mode = Some(typist.target.mode());
    seen.word = Some(typist.word(plan)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Failure,
        methods::Profile,
        typing::{Fate, made_up::MadeUp},
    };

    #[test]
    fn typing_begins_only_with_facts_that_are_all_good() {
        let facts = |last| {
            [Some(true), last]
                .map(|good| Fact::new("made up", good, json!({})))
                .to_vec()
        };
        assert_eq!(refusal(&facts(Some(true))), None);
        for bad in [Some(false), None] {
            let (verdict, _) = refusal(&facts(bad)).unwrap();
            assert_eq!(verdict, Verdict::CouldNotBegin, "{bad:?}");
        }
    }

    #[test]
    fn keys_are_typed_only_into_the_wanted_input_method() {
        let ours = Active(Ok(Some(Profile::enabled(Language::Ja))));
        let foreign = Active(Ok(Some(Profile::foreign(Language::Ja))));
        let unknown = Active(Err(Failure {
            call: "made up",
            number: 5,
        }));
        for (activated, active, good) in [
            (0, ours, true),
            (1, ours, false),
            (-1, ours, false),
            (0, foreign, false),
            (0, Active(Ok(None)), false),
            (0, unknown, false),
        ] {
            let given = may_type(activated, &active, Language::Ja);
            assert_eq!(given, good, "{activated} {active:?}");
        }
        assert!(!may_type(0, &ours, Language::Zh));
    }

    /// The field of this test is never shown, and the keys go nowhere.
    #[test]
    fn no_key_is_sent_while_the_field_is_not_in_front() {
        let made = MadeUp::default();
        let mut typist = Typist::new(made.clone(), Field::unseen());
        let mut seen = Seen::default();
        let ended = attempt(&mut typist, &Plan::new(Language::Zh, false), &mut seen);
        assert!(matches!(ended, Err(Stop::Behind(_))), "{ended:?}");
        assert!(made.0.borrow().pressed.is_empty());
        assert!(seen.after_attempt.is_none() && seen.word.is_none());
    }

    #[test]
    fn one_bad_attempt_is_a_finding() {
        let mut attempts = [true; 20];
        assert_eq!(verdict(&attempts).0, Verdict::Pass);
        attempts[1] = false;
        let expected = "19 of 20 attempts gave their word with all their keys";
        assert_eq!(verdict(&attempts), (Verdict::Finding, expected.into()));
    }

    #[test]
    fn the_line_of_an_attempt_names_the_keys_that_went_wrong() {
        let word = Word {
            first: Some(2),
            amiss: vec![(0x49, Fate::Lost), (0x0D, Fate::Raw)],
            ended_early: false,
        };
        let seen = Seen {
            after_attempt: Some(1),
            after_clear: Some(2),
            word: Some(word),
            ..Seen::default()
        };
        let line = seen.line();
        assert_eq!(line["amiss"], json!(["0x49 Lost", "0x0D Raw"]));
        let presses = json!({"afterAttempt": 1, "afterClear": 2, "first": 2});
        assert_eq!(line["presses"], presses);
    }

    #[test]
    fn typing_that_stopped_cannot_be_judged_and_says_why() {
        for (stop, part) in [
            (Stop::Behind("Shell_TrayWnd".into()), "\"Shell_TrayWnd\""),
            (Stop::NoFocus, "did not have the focus"),
            (Stop::KeptFocus, "did not leave"),
            (Stop::Deaf, "no key arrived"),
            (Stop::Page("notFound".into()), "notFound"),
        ] {
            let (verdict, reason) = stopped(&stop);
            assert_eq!(verdict, Verdict::CouldNotJudge);
            assert!(reason.contains(part), "{reason}");
        }
    }
}
