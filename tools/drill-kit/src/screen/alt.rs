// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether Windows plays its sound for a wrong key when Alt comes with a letter that means nothing to the page of a shell
//! (ADR-0015 item 11 gate 11). A window that hands such a letter on to Windows gets one.
use crate::{
    End, Verdict, compose,
    guard::Permit,
    keys::{Injected, Sink},
    named,
    page::{self, Build, Page, ShellPage},
    sounds::{Listener, Sound},
    typing::{Target, Typist},
    window::{Field, Stop},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    time::{Duration, Instant},
};
use utai_drill_kit::{
    Check, Status,
    app_case::{Case, Running},
    processes::{self, Identity},
    shell_layout::ShellKind,
};
use utai_harness::logs::Line;
use windows_sys::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::Input::KeyboardAndMouse::{VK_HOME, VK_MENU},
};

const LETTERS: [u8; 3] = *b"QJZ";
/// How often each letter is pressed in each place.
const TIMES: usize = 5;
const PRESSES: usize = LETTERS.len() * TIMES;

#[derive(Debug, PartialEq, Eq)]
pub struct Order {
    machine: String,
    root: PathBuf,
    shell: ShellKind,
}
impl Order {
    pub fn parse(arguments: &[&str]) -> Option<Self> {
        let [machine, root, shell] = named(arguments, ["--machine", "--app-root", "--shell"])?;
        Some(Self {
            machine: machine.into(),
            root: root.into(),
            shell: ShellKind::parse(shell)?,
        })
    }
}

/// Where the focus is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Field,
    Outside,
}

/// Whose thread caused a sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    Shell,
    Other,
    Unknown,
}

/// What the round showed, as far as it came.
#[derive(Debug, Default)]
struct Seen {
    /// The letters that the page counted as they were pressed.
    counted: usize,
    sounds: Vec<Owner>,
    stop: Option<String>,
}

pub fn run(order: Order, print: &mut dyn FnMut(Value)) -> End {
    let ready = page::prepare(
        &order.machine,
        &order.root,
        order.shell,
        Build::Lyric,
        &[],
        print,
    );
    let (permit, layout) = match ready {
        Ok(ready) => ready,
        Err(end) => return end,
    };
    let listener = match Listener::start() {
        Ok(listener) => listener,
        Err(failure) => return (Verdict::CouldNotBegin, failure.to_string()),
    };
    // Without a sound for a key that surely causes one, silence would say nothing about the shell.
    if let Err(reason) = controls(&permit, &listener, print) {
        return (Verdict::CouldNotJudge, reason);
    }
    let root = order.root.clone();
    let mut alt = Alt {
        shell: order.shell,
        permit: &permit,
        listener,
        print,
        seen: Seen::default(),
    };
    let ended = page::run_shown(&permit, &mut alt, &root, &layout);
    page::end(ended, print)
}

/// Presses every letter in a window of our own, which first hands it to Windows and then keeps it.
fn controls(
    permit: &Permit,
    listener: &Listener,
    print: &mut dyn FnMut(Value),
) -> Result<(), String> {
    let stopped = |stop: Stop| compose::stopped(&stop).1;
    let field = Field::show(permit).map_err(|failure| failure.to_string())?;
    let input = Injected::new(permit);
    let front = field.front(permit);
    front.come(&input, || field.ready()).map_err(stopped)?;
    let mut typist = Typist::new(input, field);
    // SAFETY: Takes nothing.
    let own = unsafe { GetCurrentThreadId() };
    let mut look = || of_thread(&listener.take(), own);
    let mut counts = [Vec::new(), Vec::new()];
    for (keeps, counts) in [false, true].into_iter().zip(&mut counts) {
        typist.target.keep_alt(keeps);
        control(&mut typist, &mut look, counts).map_err(stopped)?;
        print(json!({"control": if keeps { "keeps" } else { "handsOn" }, "sounds": counts}));
    }
    covered(&counts)
}

/// A sound of another program says nothing about the window of a control.
fn of_thread(sounds: &[Sound], thread: u32) -> usize {
    sounds.iter().filter(|it| it.thread == thread).count()
}

/// The number of sounds that each letter caused.
fn control<S: Sink, T: Target>(
    typist: &mut Typist<S, T>,
    look: &mut dyn FnMut() -> usize,
    counts: &mut Vec<usize>,
) -> Result<(), Stop> {
    typist.until_arrived(&[VK_HOME])?;
    look();
    for letter in LETTERS.into_iter().flat_map(|letter| [letter; TIMES]) {
        typist.until_arrived(&[VK_MENU, letter.into()])?;
        typist.settle()?;
        counts.push(look());
    }
    Ok(())
}

fn covered([hands_on, keeps]: &[Vec<usize>; 2]) -> Result<(), String> {
    let heard = hands_on.iter().filter(|count| **count > 0).count();
    let wrong = keeps.iter().filter(|count| **count > 0).count();
    if (heard, wrong) == (PRESSES, 0) {
        return Ok(());
    }
    Err(format!(
        "the sound is not covered: {heard} of {PRESSES} letters that our window handed on caused one, and {wrong} of those \
         that it kept"
    ))
}

struct Alt<'a> {
    shell: ShellKind,
    permit: &'a Permit,
    listener: Listener,
    print: &'a mut dyn FnMut(Value),
    seen: Seen,
}
impl Alt<'_> {
    /// Gives the reason if not every letter could be pressed.
    fn press_letters(&mut self, running: &mut Running) -> Result<(), String> {
        let shell = running.shell;
        let input = Injected::new(self.permit);
        let page = ShellPage::in_front(running, self.shell, self.permit, &input, &[], self.print)?;
        let mut typist = Typist::new(input, page);
        let listener = &self.listener;
        round(
            &mut typist,
            ShellPage::leave_field,
            &mut || owners(&listener.take(), shell),
            self.print,
            &mut self.seen,
        )
        .map_err(|stop| compose::stopped(&stop).1)
    }
}
impl Case for Alt<'_> {
    const NAME: &'static str = "alt";
    /// The letters take about half a minute.
    fn limit(&self) -> Duration {
        Duration::from_secs(180)
    }
    fn steps(&mut self, running: &mut Running) -> utai_harness::Result<()> {
        self.seen.stop = self.press_letters(running).err();
        Ok(())
    }
    fn judge(&self, _lines: &[Line]) -> Vec<Check> {
        judge(&self.seen)
    }
    fn record(&self, result: &mut Value) {
        let of = |wanted| self.seen.sounds.iter().filter(|it| **it == wanted).count();
        result["counted"] = self.seen.counted.into();
        result["sounds"] = json!({
            "shell": of(Owner::Shell), "other": of(Owner::Other), "unknown": of(Owner::Unknown),
        });
    }
}

/// The processes are listed only when there was a sound.
fn owners(sounds: &[Sound], shell: Identity) -> Vec<Owner> {
    if sounds.is_empty() {
        return Vec::new();
    }
    let tree = processes::snapshot().map(|listed| processes::tree(&listed, shell));
    let tree = tree.ok();
    let owner = |sound: &Sound| owner(sound.process, tree.as_ref());
    sounds.iter().map(owner).collect()
}
fn owner(process: Option<u32>, tree: Option<&BTreeSet<Identity>>) -> Owner {
    match (process, tree) {
        (Some(process), Some(tree)) if tree.iter().any(|it| it.pid == process) => Owner::Shell,
        (Some(_), Some(_)) => Owner::Other,
        _ => Owner::Unknown,
    }
}

/// `look` gives the owners of the sounds since it was last called.
fn round<S: Sink, P: Page>(
    typist: &mut Typist<S, P>,
    leave: impl Fn(&mut P) -> Result<(), Stop>,
    look: &mut dyn FnMut() -> Vec<Owner>,
    print: &mut dyn FnMut(Value),
    seen: &mut Seen,
) -> Result<(), Stop> {
    for place in [Place::Field, Place::Outside] {
        if place == Place::Outside {
            leave(&mut typist.target)?;
        }
        wait_for_focus(typist, place)?;
        for letter in LETTERS.into_iter().flat_map(|letter| [letter; TIMES]) {
            let presses = typist.until_arrived(&[VK_MENU, letter.into()])?;
            let key = typist.target.view()?.last_key;
            let counted = is_letter(&key, letter, place);
            // For the sound, which comes after the page has done nothing with the key.
            typist.settle()?;
            let sounds = look();
            print(json!({
                "place": format!("{place:?}"),
                "presses": presses,
                "counted": counted,
                "key": key,
                "sounds": format!("{sounds:?}"),
            }));
            seen.counted += usize::from(counted);
            seen.sounds.extend(sounds);
        }
    }
    // A slow window can be behind with its last letters.
    typist.wait(P::ARRIVAL, |_| false)?;
    let late = look();
    if !late.is_empty() {
        print(json!({"late": format!("{late:?}")}));
    }
    seen.sounds.extend(late);
    Ok(())
}

/// Home changes nothing in the page, and shows where it arrived.
fn wait_for_focus<S: Sink, P: Page>(typist: &mut Typist<S, P>, place: Place) -> Result<(), Stop> {
    // The page sees a press of the page driver only after a while, so the focus stays in the field for as long.
    let until = Instant::now() + P::ARRIVAL * 5;
    loop {
        let last = Instant::now() >= until;
        typist.until_arrived(&[VK_HOME])?;
        if is_in(&typist.target.view()?.last_key, place) {
            return Ok(());
        }
        if last || place == Place::Field {
            return Err(match place {
                Place::Field => Stop::NoFocus,
                Place::Outside => Stop::KeptFocus,
            });
        }
        typist.settle()?;
    }
}

fn is_in(key: &Value, place: Place) -> bool {
    key["inField"] == (place == Place::Field)
}
/// An input method that took the letter leaves another code in the place of its own.
fn is_letter(key: &Value, letter: u8, place: Place) -> bool {
    key["altKey"] == true && key["keyCode"] == letter && is_in(key, place)
}

fn judge(seen: &Seen) -> Vec<Check> {
    let wanted = 2 * PRESSES;
    let counted = seen.counted;
    let round = Check::new(
        "ALT_ROUND",
        if seen.stop.is_none() && counted == wanted {
            Status::Pass
        } else {
            Status::CouldNotJudge
        },
        format!(
            "the page counted {counted} of {wanted} letters with Alt{}",
            seen.stop
                .as_ref()
                .map_or_else(String::new, |stop| format!("; {stop}"))
        ),
    );
    let of = |wanted| seen.sounds.iter().filter(|it| **it == wanted).count();
    let (shell, other, unknown) = (of(Owner::Shell), of(Owner::Other), of(Owner::Unknown));
    let (status, detail) = match (shell, unknown) {
        (0, 0) => (Status::Pass, "no sound of the application".into()),
        (0, _) => (
            Status::CouldNotJudge,
            format!("{unknown} sounds whose program is not known"),
        ),
        _ => (
            Status::Finding,
            format!("{shell} sounds of the application for {counted} letters with Alt"),
        ),
    };
    let detail = format!("{detail}; {other} of other programs");
    vec![round, Check::new("ALT_SOUND", status, detail)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Failure, keys::Stroke, page::View, window::Counts};
    use std::{cell::RefCell, rc::Rc};

    /// A page that counts keys, and the sounds of its window. It takes the strokes too, so no key leaves the test.
    #[derive(Default)]
    struct State {
        keys: u32,
        last: Value,
        alt: bool,
        outside: bool,
        /// The focus stays in the field.
        stuck: bool,
        /// An input method takes the letters.
        taken: bool,
        /// The keys that do not arrive, counted from 1.
        lost: Vec<u32>,
        pressed: u32,
        /// The owner of the sound that comes with each letter.
        gives: Option<Owner>,
        sounds: Vec<Owner>,
    }
    #[derive(Clone, Default)]
    struct Made(Rc<RefCell<State>>);
    impl Made {
        fn leave(&mut self) -> Result<(), Stop> {
            let mut state = self.0.borrow_mut();
            state.outside = !state.stuck;
            Ok(())
        }
        fn look(&self) -> Vec<Owner> {
            std::mem::take(&mut self.0.borrow_mut().sounds)
        }
    }
    impl Sink for Made {
        fn send(&mut self, strokes: &[Stroke]) -> Result<(), (usize, Failure)> {
            let mut state = self.0.borrow_mut();
            for stroke in strokes {
                if stroke.key == VK_MENU {
                    state.alt = !stroke.up;
                }
                if stroke.up {
                    continue;
                }
                state.pressed += 1;
                if state.lost.contains(&state.pressed) {
                    continue;
                }
                state.keys += 1;
                let code = if state.taken { 229 } else { stroke.key };
                state.last =
                    json!({"altKey": state.alt, "keyCode": code, "inField": !state.outside});
                if state.alt && stroke.key != VK_MENU {
                    let sound = state.gives;
                    state.sounds.extend(sound);
                }
            }
            Ok(())
        }
    }
    impl Target for Made {
        const ARRIVAL: Duration = Duration::from_millis(20);
        const SETTLE: Duration = Duration::ZERO;
        fn ready(&self) -> Result<(), Stop> {
            Ok(())
        }
        fn counts(&mut self) -> Result<Counts, Stop> {
            Ok(self.view()?.counts)
        }
        fn rest(&mut self) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    impl Page for Made {
        fn view(&mut self) -> Result<View, Stop> {
            let state = self.0.borrow();
            let counts = Counts {
                keys: state.keys,
                ..Counts::default()
            };
            Ok(View {
                counts,
                last_key: state.last.clone(),
                ..View::default()
            })
        }
    }

    /// What a round with this page showed, and its checks by their status.
    fn pressed(state: State) -> (Seen, [Status; 2]) {
        let made = Made(Rc::new(RefCell::new(state)));
        let mut typist = Typist::new(made.clone(), made.clone());
        let mut seen = Seen::default();
        let ended = round(
            &mut typist,
            Made::leave,
            &mut || made.look(),
            &mut |_| {},
            &mut seen,
        );
        seen.stop = ended.err().map(|stop| compose::stopped(&stop).1);
        let checks = judge(&seen);
        assert_eq!([checks[0].code, checks[1].code], ["ALT_ROUND", "ALT_SOUND"]);
        let status = [checks[0].status, checks[1].status];
        (seen, status)
    }

    #[test]
    fn only_a_sound_of_the_shell_is_a_finding() {
        for (gives, status) in [
            (None, Status::Pass),
            (Some(Owner::Other), Status::Pass),
            (Some(Owner::Shell), Status::Finding),
            (Some(Owner::Unknown), Status::CouldNotJudge),
        ] {
            let (seen, checks) = pressed(State {
                gives,
                ..State::default()
            });
            assert_eq!(checks, [Status::Pass, status], "{gives:?}");
            let sounds = if gives.is_some() { 30 } else { 0 };
            assert_eq!((seen.counted, seen.sounds.len()), (30, sounds));
        }
    }

    /// One sound is enough, and one whose program is not known does not hide it.
    #[test]
    fn a_single_sound_of_the_shell_is_a_finding() {
        let seen = Seen {
            counted: 30,
            sounds: vec![Owner::Other, Owner::Unknown, Owner::Shell],
            stop: None,
        };
        assert_eq!(judge(&seen)[1].status, Status::Finding);
    }

    #[test]
    fn a_letter_that_the_page_did_not_get_as_it_was_pressed_is_no_round() {
        let taken = State {
            taken: true,
            ..State::default()
        };
        let stuck = State {
            stuck: true,
            ..State::default()
        };
        // The Home before the first letter.
        let deaf = State {
            lost: (1..=5).collect(),
            ..State::default()
        };
        for (state, counted) in [(taken, 0), (stuck, 15), (deaf, 0)] {
            let (seen, checks) = pressed(state);
            assert_eq!(checks, [Status::CouldNotJudge, Status::Pass]);
            assert_eq!(seen.counted, counted);
        }
    }

    #[test]
    fn a_letter_counts_only_with_alt_its_own_code_and_in_its_place() {
        let key = json!({"altKey": true, "keyCode": 81, "inField": true});
        assert!(is_letter(&key, b'Q', Place::Field));
        assert!(!is_letter(&key, b'Q', Place::Outside));
        assert!(!is_letter(&key, b'J', Place::Field));
        assert!(!is_letter(&Value::Null, b'Q', Place::Outside));
        let mut without = key;
        without["altKey"] = false.into();
        assert!(!is_letter(&without, b'Q', Place::Field));
    }

    /// Key 3 is the letter after Home and Alt.
    #[test]
    fn a_letter_that_never_arrived_is_pressed_again() {
        let (seen, checks) = pressed(State {
            lost: vec![3],
            ..State::default()
        });
        assert_eq!((seen.counted, checks), (30, [Status::Pass; 2]));
    }

    #[test]
    fn a_sound_belongs_to_the_shell_only_through_a_process_of_its_tree() {
        let tree = BTreeSet::from([10, 20].map(|pid| Identity { pid, start: 1 }));
        for (process, tree, expected) in [
            (Some(10), Some(&tree), Owner::Shell),
            (Some(20), Some(&tree), Owner::Shell),
            (Some(30), Some(&tree), Owner::Other),
            (None, Some(&tree), Owner::Unknown),
            (Some(10), None, Owner::Unknown),
        ] {
            assert_eq!(owner(process, tree), expected, "{process:?}");
        }
    }

    /// A window that is behind gives the sound of its last letter when nothing is pressed any more.
    #[test]
    fn a_sound_after_the_last_letter_counts() {
        let made = Made::default();
        let mut typist = Typist::new(made.clone(), made.clone());
        let mut seen = Seen::default();
        let mut looks = 0;
        let mut behind = || {
            looks += 1;
            Vec::from_iter((looks == 2 * PRESSES + 1).then_some(Owner::Shell))
        };
        round(
            &mut typist,
            Made::leave,
            &mut behind,
            &mut |_| {},
            &mut seen,
        )
        .unwrap();
        assert_eq!(judge(&seen)[1].status, Status::Finding);
    }

    #[test]
    fn a_control_counts_the_sounds_of_each_letter() {
        let made = Made::default();
        made.0.borrow_mut().gives = Some(Owner::Other);
        // One from before the control.
        made.0.borrow_mut().sounds = vec![Owner::Other];
        let mut typist = Typist::new(made.clone(), made.clone());
        let mut counts = Vec::new();
        control(&mut typist, &mut || made.look().len(), &mut counts).unwrap();
        assert_eq!(counts, [1; PRESSES]);
    }

    #[test]
    fn a_control_hears_only_its_own_window() {
        let sounds = [7, 8, 7].map(|thread| Sound {
            thread,
            process: Some(1),
        });
        assert_eq!([7, 8, 9].map(|own| of_thread(&sounds, own)), [2, 1, 0]);
    }

    #[test]
    fn the_sound_is_covered_only_if_both_controls_hold() {
        let (heard, quiet) = (vec![1; PRESSES], vec![0; PRESSES]);
        let but_one = |counts: &[usize], count| {
            let mut counts = counts.to_vec();
            counts[7] = count;
            counts
        };
        assert_eq!(covered(&[heard.clone(), quiet.clone()]), Ok(()));
        assert_eq!(covered(&[but_one(&heard, 2), quiet.clone()]), Ok(()));
        for bad in [
            [but_one(&heard, 0), quiet.clone()],
            [heard.clone(), but_one(&quiet, 1)],
            [quiet.clone(), quiet],
            [heard, Vec::new()].map(|counts| counts[..counts.len().min(14)].to_vec()),
        ] {
            let reason = covered(&bad).unwrap_err();
            assert!(reason.starts_with("the sound is not covered"), "{reason}");
        }
    }

    #[test]
    fn an_order_names_the_machine_the_root_and_the_shell() {
        let whole = ["--shell", "tauri", "--machine", "m", "--app-root", "r"];
        let expected = Order {
            machine: "m".into(),
            root: "r".into(),
            shell: ShellKind::Tauri,
        };
        assert_eq!(Order::parse(&whole), Some(expected));
        assert_eq!(Order::parse(&whole[..4]), None);
        let other = ["--shell", "chrome", "--machine", "m", "--app-root", "r"];
        assert_eq!(Order::parse(&other), None);
    }
}
