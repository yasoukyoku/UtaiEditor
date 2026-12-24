// SPDX-License-Identifier: GPL-3.0-or-later
//! What each cell does and how it has to end. The codes are those that Windows gives without the crash client, because
//! the client leaves a crash to Windows (docs/dev/crash-capture.md). They are written down here and are not taken from
//! the code of the guardian, which the matrix checks.
use super::judge::{ENDS_WITHIN, Expected, News};
use std::time::Duration;
use utai_protocol::types::Fault;

/// The instance of the child that a cell is about.
pub const CHILD: &str = "child";
pub const CORE: &str = "core";
pub const AUDIO: &str = "audio";
/// The instance of the child that asks for dumps until the guardian ends.
pub const LEFT: &str = "left";
/// The instance of the child that notices nothing when the guardian ends, so that only the guardian's job ends it.
pub const DEAF: &str = "deaf";
/// The instance of the child that ends the guardian and all others after a time if the kit is gone.
pub const TIMER: &str = "timer";
pub const GUARDIAN: &str = "guardian";

/// The code with which "End task" of the Task Manager ends a process. The guardian ends a child of the product with it on
/// request, and the kit a guardian through the handle of its start.
pub const END_TASK: u32 = 1;
/// The shortest limit for heartbeats that a plan entry may set.
pub const HEARTBEAT_LIMIT_MS: u64 = 3000;
/// How long the end of a child that hangs may take after its start. The guardian finds the hang after one limit if the
/// child waits, but after three if it had 50 ms or more of processor time in its silence (`docs/dev/guardian.md`). From
/// then on the end has the time of every other end.
pub const HANG_ENDS_WITHIN: Duration =
    Duration::from_millis(3 * HEARTBEAT_LIMIT_MS).saturating_add(ENDS_WITHIN);

const HANDLER: &str = "crashHandler";
const PANIC: &str = "panicHook";
/// The exception code with which the panic hook asks for a dump.
const PANIC_DUMP: u32 = 0x2055_0020;
/// The code with which the guardian ends a child that hangs.
const HANG_TERMINATED: u32 = 0x2055_0010;

#[derive(Clone, Debug)]
pub struct Cell {
    pub name: &'static str,
    pub act: Act,
    /// How the child ends, or the guardian in a cell that is about the guardian.
    pub end: End,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// test-child with these words says that it is about to do what they name, and does it.
    Trigger(Words),
    /// The same, but the root of the app is so long that no dump server can listen in it.
    LongRoot(Words),
    /// test-child with these arguments ends and says nothing before.
    Quiet(&'static [&'static str]),
    /// A program that Windows cannot start.
    MissingDll,
    /// The guardian ends the child on request, with this code or its default.
    End(Option<u32>),
    /// The guardian crashes after it has written a dump whose process lives on, and starts again.
    Inject(Fault),
    /// The kit ends the guardian while it writes dumps, and starts it again.
    EndGuardian,
    /// Core and the audio engine start, are ready and are ended by the guardian on request.
    Product,
    /// The same with `restart: onFailure` for audio, as in the plan of the product. The guardian first ends each process of
    /// audio with the code of "End task", until it starts none again. Core lives on and hears of all this.
    AudioEnded,
    /// The same for one process of audio, after core has made a project: core hears the end, the restart and the start,
    /// and gives the next process of audio the project. Then the kit ends the guardian through its handle.
    AudioRestarted,
    /// As in `Product`, but the guardian ends core first with the code of "End task", and starts it no more. Audio lives
    /// on and notices that its link has ended.
    CoreEnded,
    /// test-child is ready in the place of the shell, under `restart: onFailure` as in the plan of the product, and the
    /// guardian ends each process of it with the code of "End task", until it starts none again.
    ShellEnded,
    /// test-child stops its heartbeats under `restart: onFailure` with the shortest limit. The guardian writes a dump of
    /// it, ends it and starts it again, and the next process ends in order.
    Hang,
}

/// The command line of a test-child that says what it is about to do.
#[derive(Clone, Copy, Debug)]
pub struct Words {
    /// What it says, which are also its first arguments.
    pub says: &'static str,
    /// The arguments that it does not repeat.
    pub more: &'static [&'static str],
}
impl Words {
    pub fn arguments(&self) -> Vec<&'static str> {
        self.says
            .split(' ')
            .chain(self.more.iter().copied())
            .collect()
    }
}
const fn words(says: &'static str) -> Words {
    Words { says, more: &[] }
}
/// The crash of the second start in a cell that is about the guardian.
pub const CRASHES: Words = words("accessViolation");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct End {
    pub exit: u32,
    /// The name of the code in `proc.ended`.
    pub name: &'static str,
    /// The class of the end in `proc.ended`.
    pub class: &'static str,
    pub leaves: Leaves,
}

/// What an end leaves in the crash folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaves {
    /// Neither a dump nor a record.
    Nothing,
    /// Dumps with this trigger and this exception code, each with a record.
    Dumps {
        count: usize,
        trigger: &'static str,
        code: u32,
        /// Whether the dump itself names the thread and the code. One that was asked for without an exception does not,
        /// and only its record has the code.
        names_thread: bool,
    },
    /// A record that says why there is no dump.
    Reason(&'static str),
    /// One dump that the guardian wrote from outside because the process hung, with its record. It has no exception, so
    /// neither the dump nor the record names a code, and `proc.ended` does not name it.
    HangDump,
}

const fn dump(code: u32) -> Leaves {
    Leaves::Dumps {
        count: 1,
        trigger: HANDLER,
        code,
        names_thread: true,
    }
}
const fn crash(exit: u32, name: &'static str, leaves: Leaves) -> End {
    End {
        exit,
        name,
        class: "nativeCrash",
        leaves,
    }
}
const fn access_violation(leaves: Leaves) -> End {
    crash(0xC000_0005, "STATUS_ACCESS_VIOLATION", leaves)
}
const fn fast_fail(leaves: Leaves) -> End {
    crash(0xC000_0409, "STATUS_STACK_BUFFER_OVERRUN", leaves)
}
const fn stack_overflow() -> End {
    crash(0xC000_00FD, "STATUS_STACK_OVERFLOW", dump(0xC000_00FD))
}
/// An end that the guardian does not take for a crash, with a code that is not 0: an error exit.
const fn plain(exit: u32) -> End {
    End {
        exit,
        name: "unknown",
        class: "errorExit",
        leaves: Leaves::Nothing,
    }
}

const NOT_REQUESTED: Leaves = Leaves::Reason("notRequested");
const DUMPED: End = access_violation(dump(0xC000_0005));

#[rustfmt::skip]
pub const CELLS: &[Cell] = &[
    Cell { name: "accessViolation", act: Act::Trigger(words("accessViolation")), end: DUMPED },
    Cell { name: "stackOverflow", act: Act::Trigger(words("stackOverflow")), end: stack_overflow() },
    Cell { name: "stackOverflowThread", act: Act::Trigger(words("stackOverflow --thread")), end: stack_overflow() },
    Cell { name: "heapCorruption", act: Act::Trigger(words("heapCorruption")),
        end: crash(0xC000_0374, "STATUS_HEAP_CORRUPTION", dump(0xC000_0374)) },
    Cell { name: "abort", act: Act::Trigger(words("abort")), end: fast_fail(dump(0x4000_0015)) },
    Cell { name: "purecall", act: Act::Trigger(words("purecall")), end: fast_fail(dump(0xC000_0025)) },
    Cell { name: "invalidParameter", act: Act::Trigger(words("invalidParameter")), end: fast_fail(dump(0xC000_000D)) },
    Cell { name: "cppRaised", act: Act::Trigger(words("cppException")),
        end: crash(0xE06D_7363, "MSVC_CPP_EXCEPTION", dump(0xE06D_7363)) },
    Cell { name: "cppRethrown", act: Act::Trigger(words("cppException --rethrow")), end: fast_fail(dump(0xE06D_7363)) },
    Cell { name: "cppTyped", act: Act::Trigger(words("cppException --thread")), end: fast_fail(dump(0xE06D_7363)) },
    // Neither runs code of the process any more, so nobody asks for a dump.
    Cell { name: "fastFail", act: Act::Trigger(words("fastFail --code 2")), end: fast_fail(NOT_REQUESTED) },
    Cell { name: "rustAbort", act: Act::Trigger(words("rustAbort")), end: fast_fail(NOT_REQUESTED) },
    // A panic that ends the program is a crash, and the panic hook asks for a dump.
    Cell { name: "panic", act: Act::Trigger(words("panic")), end: crash(101, "RUST_PANIC_EXIT",
        Leaves::Dumps { count: 1, trigger: PANIC, code: PANIC_DUMP, names_thread: true }) },
    Cell { name: "missingDll", act: Act::MissingDll,
        end: crash(0xC000_0135, "STATUS_DLL_NOT_FOUND", Leaves::Reason("notStarted")) },
    // The process lives on after each dump and then ends without a word to the guardian.
    Cell { name: "requestDumps", act: Act::Trigger(Words { says: "requestDump", more: &["--count", "3"] }), end: End {
        exit: 0, name: "STATUS_SUCCESS", class: "silentExit",
        leaves: Leaves::Dumps { count: 3, trigger: PANIC, code: PANIC_DUMP, names_thread: false } } },
    // Without the client there is no dump, so the dumps of the other cells come from it.
    Cell { name: "noClient", act: Act::Trigger(Words { says: "accessViolation", more: &["--no-client"] }),
        end: access_violation(NOT_REQUESTED) },
    Cell { name: "exitOne", act: Act::Quiet(&["exitCode", "1"]), end: plain(1) },
    Cell { name: "endDefault", act: Act::End(None), end: plain(1) },
    Cell { name: "endOwnCode", act: Act::End(Some(0xE000_0001)), end: plain(0xE000_0001) },
    Cell { name: "guardianAccessViolation", act: Act::Inject(Fault::AccessViolation), end: access_violation(Leaves::Nothing) },
    Cell { name: "guardianFastFail", act: Act::Inject(Fault::FastFail), end: fast_fail(Leaves::Nothing) },
    Cell { name: "guardianEnded", act: Act::EndGuardian, end: plain(1) },
    Cell { name: "longRoot", act: Act::LongRoot(words("accessViolation")), end: access_violation(Leaves::Reason("noChannel")) },
    Cell { name: "product", act: Act::Product, end: plain(1) },
    Cell { name: "audioEnded", act: Act::AudioEnded, end: plain(END_TASK) },
    Cell { name: "audioRestarted", act: Act::AudioRestarted, end: plain(END_TASK) },
    Cell { name: "coreEnded", act: Act::CoreEnded, end: plain(END_TASK) },
    Cell { name: "shellEnded", act: Act::ShellEnded, end: plain(END_TASK) },
    Cell { name: "hang", act: Act::Hang, end: End {
        exit: HANG_TERMINATED, name: "HANG_TERMINATED_EXIT", class: "hang", leaves: Leaves::HangDump } },
];

const STARTED: &str = "proc.started";
const ENDED: &str = "proc.ended";
const RESTARTING: &str = "proc.restarting";
const NOT_RESTARTED: &str = "proc.notRestarted";
/// One process that started and ended, and was not started again.
const ONCE: [&str; 2] = [STARTED, ENDED];
/// One process that ended, was started again, and of which the next process still runs.
const AGAIN: [&str; 4] = [STARTED, ENDED, RESTARTING, STARTED];
/// One process that hung and was ended, and the next one, which ended in order.
const HUNG_ONCE: [&str; 7] = [
    STARTED,
    "proc.hang",
    ENDED,
    RESTARTING,
    STARTED,
    ENDED,
    NOT_RESTARTED,
];
/// How many processes of an instance that goes on ending there are: the first one and three restarts, which are all that a
/// window of time has (docs/dev/guardian.md).
pub const STARTS: usize = 4;
const UNTIL_THE_LAST: [&str; 3 * STARTS] = [
    STARTED,
    ENDED,
    RESTARTING,
    STARTED,
    ENDED,
    RESTARTING,
    STARTED,
    ENDED,
    RESTARTING,
    STARTED,
    ENDED,
    NOT_RESTARTED,
];

impl Cell {
    /// What each start of the guardian in this cell has to give, in their order.
    pub fn expected(&self) -> Vec<Expected> {
        let start = |ends: Vec<(&'static str, End)>| Expected {
            within: ENDS_WITHIN,
            windows: 0,
            guardian: 0,
            ends,
            says: None,
            captures: vec![(GUARDIAN, false)],
            finished: None,
            news: None,
        };
        // Each process of core and audio says that a crash of it leaves a dump.
        let product = vec![(GUARDIAN, false), (CORE, true), (AUDIO, true)];
        let news = |about, said: &[&'static str], core: Option<&[&'static str]>, loads| News {
            about,
            guardian: said.to_vec(),
            core: core.map(<[_]>::to_vec),
            off: None,
            loads,
        };
        match self.act {
            Act::Inject(_) | Act::EndGuardian => vec![
                Expected {
                    guardian: self.end.exit,
                    ..start(Vec::new())
                },
                // The second start works like any other and has first put in order what the first one left.
                Expected {
                    says: Some(CRASHES.says),
                    finished: Some("crash.previousDump"),
                    ..start(vec![(CHILD, DUMPED)])
                },
            ],
            Act::Product => vec![Expected {
                captures: product,
                ..start(vec![(AUDIO, self.end), (CORE, self.end), (TIMER, self.end)])
            }],
            Act::AudioEnded => vec![Expected {
                captures: [product, vec![(AUDIO, true); STARTS - 1]].concat(),
                news: Some(News {
                    off: Some("PROC_RESTART_BUDGET_SPENT"),
                    // The last line of the guardian is no message: core hears it as the error of the last end.
                    ..news(
                        AUDIO,
                        &UNTIL_THE_LAST,
                        Some(&UNTIL_THE_LAST[..3 * STARTS - 1]),
                        0,
                    )
                }),
                ..start(vec![(AUDIO, self.end), (CORE, self.end), (TIMER, self.end)])
            }],
            // Core and the timer do not end before the guardian, and the kit ends the guardian.
            Act::AudioRestarted => vec![Expected {
                guardian: END_TASK,
                captures: [product, vec![(AUDIO, true)]].concat(),
                news: Some(news(AUDIO, &AGAIN, Some(&AGAIN), 2)),
                ..start(vec![(AUDIO, self.end)])
            }],
            // Core hears nothing about itself.
            Act::CoreEnded => vec![Expected {
                captures: product,
                news: Some(news(CORE, &ONCE, Some(&[]), 0)),
                ..start(vec![(CORE, self.end), (AUDIO, self.end), (TIMER, self.end)])
            }],
            Act::ShellEnded => vec![Expected {
                news: Some(news(CHILD, &UNTIL_THE_LAST, None, 0)),
                ..start(vec![(CHILD, self.end)])
            }],
            Act::Hang => vec![Expected {
                within: HANG_ENDS_WITHIN,
                news: Some(news(CHILD, &HUNG_ONCE, None, 0)),
                ..start(vec![(CHILD, self.end)])
            }],
            Act::Trigger(words) | Act::LongRoot(words) => vec![Expected {
                says: Some(words.says),
                ..start(vec![(CHILD, self.end)])
            }],
            Act::Quiet(_) | Act::MissingDll | Act::End(_) => vec![start(vec![(CHILD, self.end)])],
        }
    }
}
