// SPDX-License-Identifier: GPL-3.0-or-later
//! The only module of the kit that sends input; `tests/screen.rs` keeps it so.
use crate::{Failure, guard::Permit};
use std::{
    ptr,
    sync::atomic::{AtomicU16, Ordering::Relaxed},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, SetLastError},
    UI::Input::KeyboardAndMouse::{
        GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC_EX, MapVirtualKeyExW, SendInput,
    },
};

/// Input can be blocked for a moment, so a key that has to come up is tried for this long, with this pause.
const RELEASE: Duration = Duration::from_secs(1);
const PAUSE: Duration = Duration::from_millis(50);

/// The last key that did not come up, or 0.
static STUCK: AtomicU16 = AtomicU16::new(0);

/// The key that is still down because Windows took no release of it. It is asked at the end of the program, so that it also
/// tells of a release after a panic.
pub fn stuck() -> Option<u16> {
    Some(STUCK.load(Relaxed)).filter(|key| *key != 0)
}

/// One half of a key press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stroke {
    pub key: u16,
    pub up: bool,
}

/// Where strokes go.
pub trait Sink {
    /// Gives the number of strokes that went in, from the first one on, when not all did.
    fn send(&mut self, strokes: &[Stroke]) -> Result<(), (usize, Failure)>;
}

/// Presses keys and lets go of each one, whatever happens between the two.
pub struct Keyboard<S: Sink> {
    sink: S,
    down: Vec<u16>,
    sent: u32,
}
impl<S: Sink> Keyboard<S> {
    pub fn new(sink: S) -> Self {
        Self {
            sink,
            down: Vec::new(),
            sent: 0,
        }
    }
    /// The number of keys that went down so far.
    pub fn sent(&self) -> u32 {
        self.sent
    }
    /// The keys go down in this order and come up in the opposite one. All of it goes in one call, so that no other input
    /// comes between.
    pub fn press(&mut self, keys: &[u16]) -> Result<(), Failure> {
        // Noted before the call, so that a panic in it leaves the keys to `drop`.
        self.down.extend(keys);
        let strokes = |up| move |key: &u16| Stroke { key: *key, up };
        let all: Vec<_> = keys
            .iter()
            .map(strokes(false))
            .chain(keys.iter().rev().map(strokes(true)))
            .collect();
        let (taken, ended) = match self.sink.send(&all) {
            Ok(()) => (all.len(), Ok(())),
            Err((taken, failure)) => (taken, Err(failure)),
        };
        let down = taken.min(keys.len());
        self.sent += down as u32;
        self.down.truncate(down - (taken - down));
        self.release();
        ended
    }
    fn release(&mut self) {
        while let Some(key) = self.down.pop() {
            let start = Instant::now();
            loop {
                // Asked before the call, so that one more call follows however long the pause became.
                let last = start.elapsed() >= RELEASE;
                if self.sink.send(&[Stroke { key, up: true }]).is_ok() {
                    break;
                }
                if last {
                    STUCK.store(key, Relaxed);
                    break;
                }
                thread::sleep(PAUSE);
            }
        }
    }
}
impl<S: Sink> Drop for Keyboard<S> {
    fn drop(&mut self) {
        self.release();
    }
}

/// The input of Windows, which goes to whatever window is in front.
pub struct Injected(());
impl Injected {
    pub fn new(_permit: &Permit) -> Self {
        Self(())
    }
    /// A mouse event that does nothing. Windows lets the program that sent the last input bring its window to the front.
    pub fn touch(&self) -> Result<(), Failure> {
        let nothing = INPUT {
            r#type: INPUT_MOUSE,
            ..Default::default()
        };
        inject(&[nothing]).map_err(|(_, failure)| failure)
    }
}
impl Sink for Injected {
    fn send(&mut self, strokes: &[Stroke]) -> Result<(), (usize, Failure)> {
        let inputs: Vec<_> = strokes
            .iter()
            .map(|stroke| input(*stroke, scan_code(stroke.key)))
            .collect();
        inject(&inputs)
    }
}

/// The scan code that the present layout has for the key, with 0xE0 in front for an extended key, or 0.
fn scan_code(key: u16) -> u32 {
    // SAFETY: Plain queries; 0 is the calling thread.
    unsafe { MapVirtualKeyExW(u32::from(key), MAPVK_VK_TO_VSC_EX, GetKeyboardLayout(0)) }
}

/// The stroke as a keyboard would send it.
fn input(stroke: Stroke, scan: u32) -> INPUT {
    let extended = if scan > 0xFF {
        KEYEVENTF_EXTENDEDKEY
    } else {
        0
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: stroke.key,
                wScan: (scan & 0xFF) as u16,
                dwFlags: extended | if stroke.up { KEYEVENTF_KEYUP } else { 0 },
                ..Default::default()
            },
        },
    }
}

fn inject(inputs: &[INPUT]) -> Result<(), (usize, Failure)> {
    // SAFETY: Resets an error of this thread, because the call does not always set one.
    unsafe { SetLastError(0) };
    // SAFETY: A live array with its length and the size of one entry.
    let taken = unsafe {
        SendInput(
            inputs.len() as u32,
            ptr::from_ref(inputs).cast(),
            size_of::<INPUT>() as i32,
        )
    } as usize;
    if taken == inputs.len() {
        return Ok(());
    }
    // SAFETY: Reads the error of the call above.
    let number = unsafe { GetLastError() };
    let call = "SendInput";
    Err((taken, Failure { call, number }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::RefCell,
        panic::{AssertUnwindSafe, catch_unwind},
        rc::Rc,
    };

    /// Keeps what it is told. At the call `bad.0` it takes only `bad.1` strokes, or panics after the first one. After that
    /// call it takes nothing for the time `blocked`.
    #[derive(Clone, Default)]
    struct Made {
        taken: Rc<RefCell<Vec<Stroke>>>,
        calls: usize,
        bad: Option<(usize, Option<usize>)>,
        blocked: Duration,
        since: Option<Instant>,
    }
    impl Sink for Made {
        fn send(&mut self, strokes: &[Stroke]) -> Result<(), (usize, Failure)> {
            self.calls += 1;
            let blocked = self.since.is_some_and(|at| at.elapsed() < self.blocked);
            let bad = if blocked {
                Some((self.calls, Some(0)))
            } else {
                self.bad.filter(|(call, _)| *call == self.calls)
            };
            if bad.is_some() && !blocked {
                self.since = Some(Instant::now());
            }
            let count = bad.map_or(strokes.len(), |(_, count)| count.unwrap_or(1));
            self.taken.borrow_mut().extend(&strokes[..count]);
            match bad {
                None => Ok(()),
                Some((_, None)) => panic!("made up"),
                Some(_) => Err((
                    count,
                    Failure {
                        call: "made up",
                        number: 5,
                    },
                )),
            }
        }
    }
    /// The keys that are still down after these strokes. A key must not go up before it went down.
    fn still_down(strokes: &[Stroke]) -> Vec<u16> {
        let mut down = Vec::new();
        for stroke in strokes {
            if stroke.up {
                let place = down.iter().position(|key| *key == stroke.key);
                down.remove(place.expect("a key goes up that is not down"));
            } else {
                down.push(stroke.key);
            }
        }
        down
    }

    #[test]
    fn a_press_is_the_key_down_and_up() {
        let made = Made::default();
        Keyboard::new(made.clone()).press(&[0x4B]).unwrap();
        let expected = [false, true].map(|up| Stroke { key: 0x4B, up });
        assert_eq!(*made.taken.borrow(), expected);
    }

    /// Alt with Q. If Windows takes only a part of it, the rest that is down comes up all the same.
    #[test]
    fn a_held_key_goes_down_first_and_comes_up_last() {
        for taken in 0..=4 {
            let made = Made {
                bad: (taken < 4).then_some((1, Some(taken))),
                ..Made::default()
            };
            let mut keyboard = Keyboard::new(made.clone());
            assert_eq!(keyboard.press(&[0x12, 0x51]).is_ok(), taken == 4);
            assert_eq!(keyboard.sent(), taken.min(2) as u32, "{taken}");
            let whole = [(0x12, false), (0x51, false), (0x51, true), (0x12, true)]
                .map(|(key, up)| Stroke { key, up });
            let expected = match taken {
                0 => vec![],
                1 => vec![whole[0], whole[3]],
                _ => whole.to_vec(),
            };
            assert_eq!(*made.taken.borrow(), expected, "{taken}");
        }
    }

    #[test]
    fn a_key_comes_up_when_only_its_first_half_went_in() {
        let made = Made {
            bad: Some((2, Some(1))),
            ..Made::default()
        };
        let mut keyboard = Keyboard::new(made.clone());
        keyboard.press(&[0x4B]).unwrap();
        assert_eq!(keyboard.press(&[0x41]).unwrap_err().number, 5);
        assert_eq!(made.taken.borrow().len(), 4);
        assert!(still_down(&made.taken.borrow()).is_empty());
        // Both went down, and that counts also where the press failed.
        assert_eq!(keyboard.sent(), 2);
    }

    /// Both parts are in one test, because the key that stays down is known to the whole program.
    #[test]
    fn a_release_outlasts_a_short_block_and_a_key_that_stays_down_is_named() {
        let press = |blocked| {
            let made = Made {
                bad: Some((1, Some(1))),
                blocked,
                ..Made::default()
            };
            assert!(Keyboard::new(made.clone()).press(&[0x4B]).is_err());
            still_down(&made.taken.borrow())
        };
        assert!(press(Duration::from_millis(200)).is_empty());
        assert_eq!(stuck(), None);
        assert_eq!(press(Duration::from_secs(60)), [0x4B]);
        assert_eq!(stuck(), Some(0x4B));
    }

    #[test]
    fn a_key_comes_up_when_the_program_fails_between_the_halves() {
        let made = Made {
            bad: Some((1, None)),
            ..Made::default()
        };
        let mut keyboard = Keyboard::new(made.clone());
        let ended = catch_unwind(AssertUnwindSafe(move || keyboard.press(&[0x4B])));
        assert!(ended.is_err());
        assert_eq!(made.taken.borrow().len(), 2);
        assert!(still_down(&made.taken.borrow()).is_empty());
    }

    #[test]
    fn nothing_is_sent_after_a_press_that_did_not_go_in() {
        let made = Made {
            bad: Some((1, Some(0))),
            ..Made::default()
        };
        let mut keyboard = Keyboard::new(made.clone());
        assert!(keyboard.press(&[0x4B]).is_err());
        assert_eq!(keyboard.sent(), 0);
        drop(keyboard);
        assert!(made.taken.borrow().is_empty());
    }

    /// The scan codes are those of Enter and, in the Japanese layout, of the key that turns the input method on.
    #[test]
    fn a_stroke_carries_the_key_its_scan_code_and_its_direction() {
        assert_eq!(scan_code(0x0D), 0x1C);
        for (key, scan, low, extended) in [
            (0x0D, 0x1C, 0x1C, 0),
            (0x16, 0xE0F2, 0xF2, KEYEVENTF_EXTENDEDKEY),
        ] {
            for (up, direction) in [(false, 0), (true, KEYEVENTF_KEYUP)] {
                let made = input(Stroke { key, up }, scan);
                assert_eq!(made.r#type, INPUT_KEYBOARD);
                // SAFETY: The type says which part of the union is set.
                let made = unsafe { made.Anonymous.ki };
                assert_eq!((made.wVk, made.wScan), (key, low));
                assert_eq!(made.dwFlags, extended | direction);
            }
        }
    }
}
