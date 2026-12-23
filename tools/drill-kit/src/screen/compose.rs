// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether keys that a program sends start a composition: typed into a window of our own, where no web engine is
//! involved, once with the input method that the window got by itself and once with the one that we ask for.
use crate::{
    End, Verdict,
    facts::{self, Fact},
    guard::{self, Permit},
    keys::{Injected, Keyboard, Sink},
    methods::{Active, Language, Methods},
    window::{Counts, Field, Mode, Stop, pump},
};
use serde_json::{Value, json};
use std::time::Duration;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_IME_ON, VK_RETURN, VK_SPACE};

const ATTEMPTS: u32 = 3;
/// For what an input method answers to a key.
const ANSWER: Duration = Duration::from_secs(2);
/// For a key to arrive.
const ARRIVAL: Duration = Duration::from_secs(1);
/// After a key whose effect no message ends, such as the text after a composition.
const SETTLE: Duration = Duration::from_millis(300);

/// How the window came to its input method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// It is the default of the user.
    Default,
    /// The window was asked to change its language, and the input method was activated for the session.
    Activated,
}
impl Way {
    fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Activated => "activated",
        }
    }
}

/// What an attempt types, in this order. The letters start a composition, and `confirm` is pressed only if one runs.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    /// Turns the input method on. Pinyin has no such key and starts turned on, unless the user has set it to English; the
    /// conversion mode in the output tells.
    on: Option<u16>,
    letters: &'static str,
    confirm: &'static [u16],
}
impl Plan {
    /// Every second attempt also uses Space, which converts in Japanese and takes the first word in Chinese.
    fn new(language: Language, attempt: u32) -> Self {
        let space = attempt.is_multiple_of(2);
        match language {
            Language::Ja => Self {
                on: Some(VK_IME_ON),
                letters: "KATU",
                confirm: if space {
                    &[VK_SPACE, VK_RETURN]
                } else {
                    &[VK_RETURN]
                },
            },
            Language::Zh => Self {
                on: None,
                letters: "NIHAO",
                confirm: if space { &[VK_SPACE] } else { &[VK_RETURN] },
            },
        }
    }
}

/// The name of the text that came, if it is one that the letters make. Any other text stays out of the output.
fn sample(language: Language, text: &str) -> &'static str {
    match (language, text) {
        (_, "") => "none",
        (Language::Ja, "katu") | (Language::Zh, "nihao") => "letters",
        (Language::Ja, "\u{304B}\u{3064}") => "kana",
        (Language::Zh, "\u{4F60}\u{597D}") => "han",
        _ => "other",
    }
}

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
    if let Err(stop) = field.come_to_front(&input) {
        return stopped(&stop);
    }
    let mut keyboard = Keyboard::new(input);
    let mut ways = Vec::new();
    for way in [Way::Default, Way::Activated] {
        let fact = prepare(&permit, &methods, &field, way, language);
        print(fact.line());
        let mut composed = Vec::new();
        if fact.good == Some(true) {
            for number in 1..=ATTEMPTS {
                let plan = Plan::new(language, number);
                let (before, sent) = (Counts::now(), keyboard.sent());
                let mut mode = None;
                let ended = attempt(&mut keyboard, &field, &plan, &mut mode);
                let counts = Counts::now().since(before);
                let conversion = mode.and_then(|mode| mode.conversion);
                let text = field.text();
                print(json!({
                    "attempt": number,
                    "way": way.name(),
                    "language": language.name(),
                    "open": mode.map(|mode| mode.open),
                    "conversion": conversion.map(|mode| format!("0x{mode:04X}")),
                    "profile": methods.active().line(language),
                    "compositions": {"started": counts.started, "ended": counts.ended},
                    "keys": {
                        "sent": keyboard.sent() - sent,
                        "arrived": counts.keys,
                        "processed": counts.processed,
                    },
                    "text": {"length": text.encode_utf16().count(), "sample": sample(language, &text)},
                }));
                if let Err(stop) = ended {
                    return stopped(&stop);
                }
                composed.push(counts.started > 0);
            }
        }
        ways.push((way, composed));
    }
    verdict(&ways)
}

/// Nothing is typed unless every fact is good. One that could not be read is not good.
fn refusal(facts: &[Fact]) -> Option<End> {
    let (verdict, reason) = facts::verdict(facts);
    (verdict != Verdict::Pass).then_some((Verdict::CouldNotBegin, reason))
}

fn stopped(stop: &Stop) -> End {
    let reason = match stop {
        Stop::Behind(class) => format!("a window of the class {class:?} was in front"),
        Stop::NoFocus => "our window was in front, but its field did not have the focus".into(),
        Stop::Failed(failure) => failure.to_string(),
    };
    (Verdict::CouldNotJudge, reason)
}

/// Each way with whether each of its attempts started a composition; none where the input method did not become active.
fn verdict(ways: &[(Way, Vec<bool>)]) -> End {
    let results: Vec<_> = ways
        .iter()
        .map(|(way, composed)| {
            let good = composed.iter().filter(|composed| **composed).count();
            match composed.len() {
                0 => format!("{}: not active", way.name()),
                all => format!("{}: {good} of {all} composed", way.name()),
            }
        })
        .collect();
    let typed = |(_, composed): &&(Way, Vec<bool>)| !composed.is_empty();
    let verdict = if ways
        .iter()
        .filter(typed)
        .any(|(_, composed)| composed.iter().all(|composed| *composed))
    {
        Verdict::Pass
    } else if ways.iter().any(|way| typed(&way)) {
        Verdict::Finding
    } else {
        Verdict::CouldNotJudge
    };
    (verdict, results.join(", "))
}

fn prepare(
    permit: &Permit,
    methods: &Methods,
    field: &Field,
    way: Way,
    language: Language,
) -> Fact {
    let mut line = json!({"way": way.name(), "language": language.name()});
    let mut activated = None;
    if way == Way::Activated {
        match field.request_language(permit, language.id()) {
            Ok(()) => {
                line["changed"] = pump(ANSWER, || field.language() == language.id()).into();
            }
            Err(error) => line["error"] = error.into(),
        }
        let code = methods.activate(permit, language);
        line["hresult"] = format!("0x{code:08X}").into();
        activated = Some(code);
    }
    let mut active = methods.active();
    pump(ANSWER, || {
        active = methods.active();
        active.is(language)
    });
    line["profile"] = active.line(language);
    line["inputLanguage"] = format!("0x{:04X}", field.language()).into();
    let good = may_type(activated, &active, language);
    Fact::new("active", Some(good), line)
}

/// Keys are typed only into the wanted input method. `activated` is what `Methods::activate` gave, if this way calls it:
/// 1 is no error there, but means that the user has not enabled the input method.
fn may_type(activated: Option<i32>, active: &Active, language: Language) -> bool {
    activated.is_none_or(|code| code == 0) && active.is(language)
}

/// Types the plan into the empty field. `mode` becomes the one in which the input method gets the letters; it stays empty
/// if the typing stops before them.
fn attempt<S: Sink>(
    keyboard: &mut Keyboard<S>,
    field: &Field,
    plan: &Plan,
    mode: &mut Option<Mode>,
) -> Result<(), Stop> {
    let mut press = |key| {
        field.ready()?;
        let keys = Counts::now().keys;
        keyboard.press(key).map_err(Stop::Failed)?;
        // A key that the input method keeps to itself may never arrive.
        pump(ARRIVAL, || Counts::now().keys != keys);
        Ok(())
    };
    field.clear();
    if let Some(on) = plan.on {
        press(on)?;
        pump(ANSWER, || field.mode().open);
    }
    *mode = Some(field.mode());
    let before = Counts::now();
    for letter in plan.letters.bytes() {
        press(letter.into())?;
    }
    if pump(ANSWER, || Counts::now().started != before.started) {
        for key in plan.confirm {
            press(*key)?;
            pump(SETTLE, || false);
        }
        pump(ANSWER, || !Counts::now().since(before).composing());
        // So that nothing of this attempt is left for the next one.
        for _ in 0..5 {
            if !Counts::now().since(before).composing() {
                break;
            }
            press(VK_ESCAPE)?;
            pump(SETTLE, || false);
        }
    }
    pump(SETTLE, || false);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Failure, keys::Stroke, methods::Profile};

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
            (None, ours, true),
            (Some(0), ours, true),
            (Some(1), ours, false),
            (Some(-1), ours, false),
            (None, foreign, false),
            (Some(0), foreign, false),
            (Some(0), Active(Ok(None)), false),
            (Some(0), unknown, false),
        ] {
            let given = may_type(activated, &active, Language::Ja);
            assert_eq!(given, good, "{activated:?} {active:?}");
        }
        assert!(!may_type(None, &ours, Language::Zh));
    }

    /// The field of this test is never shown, and the keys go nowhere.
    #[test]
    fn no_key_is_sent_while_the_field_is_not_in_front() {
        struct Nowhere;
        impl Sink for Nowhere {
            fn send(&mut self, _: &[Stroke]) -> Result<(), (usize, Failure)> {
                Ok(())
            }
        }
        let field = Field::unseen();
        for (language, reached_the_letters) in [(Language::Ja, false), (Language::Zh, true)] {
            let mut keyboard = Keyboard::new(Nowhere);
            let mut mode = None;
            let plan = Plan::new(language, 1);
            let ended = attempt(&mut keyboard, &field, &plan, &mut mode);
            assert!(matches!(ended, Err(Stop::Behind(_))), "{ended:?}");
            assert_eq!(keyboard.sent(), 0);
            assert_eq!(mode.is_some(), reached_the_letters);
        }
    }

    #[test]
    fn the_plans_are_the_keys_of_the_check() {
        let keys = |language, attempt| {
            let plan = Plan::new(language, attempt);
            (plan.on, plan.letters, plan.confirm)
        };
        let on = Some(VK_IME_ON);
        assert_eq!(keys(Language::Ja, 1), (on, "KATU", &[VK_RETURN][..]));
        let convert = &[VK_SPACE, VK_RETURN][..];
        assert_eq!(keys(Language::Ja, 2), (on, "KATU", convert));
        assert_eq!(keys(Language::Ja, 3), keys(Language::Ja, 1));
        assert_eq!(keys(Language::Zh, 1), (None, "NIHAO", &[VK_RETURN][..]));
        assert_eq!(keys(Language::Zh, 2), (None, "NIHAO", &[VK_SPACE][..]));
    }

    #[test]
    fn only_the_fixed_samples_have_a_name() {
        for (language, text, name) in [
            (Language::Ja, "", "none"),
            (Language::Ja, "katu", "letters"),
            (Language::Ja, "\u{304B}\u{3064}", "kana"),
            (Language::Ja, "\u{4F60}\u{597D}", "other"),
            (Language::Zh, "nihao", "letters"),
            (Language::Zh, "\u{4F60}\u{597D}", "han"),
            (Language::Zh, "katu", "other"),
        ] {
            assert_eq!(sample(language, text), name, "{text}");
        }
    }

    #[test]
    fn a_way_works_only_when_every_attempt_composed() {
        let end = |default: &[bool], activated: &[bool]| {
            verdict(&[
                (Way::Default, default.into()),
                (Way::Activated, activated.into()),
            ])
        };
        let all = &[true; 3][..];
        let some = &[true, false, true][..];
        for (default, activated, expected) in [
            (all, &[][..], Verdict::Pass),
            (&[][..], all, Verdict::Pass),
            (some, all, Verdict::Pass),
            (some, some, Verdict::Finding),
            (&[false; 3], &[][..], Verdict::Finding),
            (&[][..], some, Verdict::Finding),
            (&[][..], &[][..], Verdict::CouldNotJudge),
        ] {
            assert_eq!(
                end(default, activated).0,
                expected,
                "{default:?} {activated:?}"
            );
        }
        assert_eq!(
            end(some, &[]).1,
            "default: 2 of 3 composed, activated: not active"
        );
    }

    #[test]
    fn typing_that_stopped_cannot_be_judged_and_says_why() {
        for (stop, part) in [
            (Stop::Behind("Shell_TrayWnd".into()), "\"Shell_TrayWnd\""),
            (Stop::NoFocus, "our window was in front"),
        ] {
            let (verdict, reason) = stopped(&stop);
            assert_eq!(verdict, Verdict::CouldNotJudge);
            assert!(reason.contains(part), "{reason}");
        }
    }
}
