// SPDX-License-Identifier: GPL-3.0-or-later
//! Panics: the record in the log first, then a dump, then what the process chose.
//!
//! The hook runs on the thread that panicked, before its stack unwinds, so the dump shows where the panic came from. It
//! asks for the dump itself. crash-handler's `simulate_exception` would run the callback of a crash: it would hold the
//! lock that a real crash needs and take the connection that waits for one.
use crate::{
    channel::{DUMP_WAIT_MS, ask},
    connection::DumpOutcome,
    handler::{LINK, announcement},
};
use serde_json::{Value, json};
use std::{
    backtrace::Backtrace,
    cell::Cell,
    env,
    io::{self, Write},
    panic::{AssertUnwindSafe, PanicHookInfo, catch_unwind, set_hook, take_hook},
    process, ptr,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    thread,
    time::Instant,
};
use utai_crash_format::{PANIC_DUMP_CODE, PANIC_DUMPS_MAX, Trigger, panic_frame};
use windows_sys::Win32::System::{
    Diagnostics::Debug::{CONTEXT, EXCEPTION_POINTERS, EXCEPTION_RECORD, RtlCaptureContext},
    Threading::GetCurrentThreadId,
};

/// The text with which the core library ends a process whose panic reached a function that cannot unwind. A test holds
/// it against the library.
const CANNOT_UNWIND: &str = "panic in a function that cannot unwind";

thread_local! {
    /// How many recoverable regions this thread is in.
    static REGIONS: Cell<u32> = const { Cell::new(0) };
    /// The last panic of this thread asked for a dump.
    static ASKED: Cell<bool> = const { Cell::new(false) };
}
/// How many dumps this process asked for because of a panic.
static DUMPS: AtomicU32 = AtomicU32::new(0);

/// What a process does after the report of a panic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterPanic {
    /// Ends with this code, unless a [`recoverable`] region turns the panic into an error.
    Exit(i32),
    /// Lets the panic unwind.
    Return,
    /// Calls the hook that was there before, then lets the panic unwind. If the `clean` of [`report_cleaned_panics`]
    /// changed the text, it writes the standard report with the cleaned text to stderr instead: the hook before would
    /// get the text as it is.
    PreviousHook,
}

/// Whether a panic asks for a dump, and why not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DumpPlan {
    Asked,
    /// The panic is in a region that turns it into an error.
    Recoverable,
    /// The hook runs again for a panic that ends the process, and asked the first time.
    AlreadyAsked,
    /// The process asked `PANIC_DUMPS_MAX` times.
    LimitReached,
    /// The process has no dump server.
    NoChannel,
}

impl DumpPlan {
    /// The name in the log.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Asked => "asked",
            Self::Recoverable => "recoverable",
            Self::AlreadyAsked => "alreadyAsked",
            Self::LimitReached => "limitReached",
            Self::NoChannel => "noChannel",
        }
    }
}

/// What a process logs about a panic, in this order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanicEvent<'a> {
    /// The event `<role>.panic`. The request comes after it, so that the record is there whatever happens then.
    Panicked {
        /// The text of the panic. It can hold a text of Windows in the language of the user.
        message: &'a str,
        location: Option<String>,
        thread: Option<String>,
        dump: DumpPlan,
    },
    /// The event `crash.panicDump`, only after `Asked`.
    DumpEnded { outcome: DumpOutcome, ms: u64 },
}

impl PanicEvent<'_> {
    /// The fields of the event, with the same names in every process.
    pub fn fields(&self) -> Value {
        match self {
            Self::Panicked {
                message,
                location,
                thread,
                dump,
            } => json!({
                "message": message,
                "location": location,
                "thread": thread,
                "dump": dump.name(),
            }),
            Self::DumpEnded { outcome, ms } => json!({"outcome": outcome.name(), "ms": ms}),
        }
    }
}

/// Reports every panic of this process from now on. `log` must not panic: a panic inside the hook ends the process.
pub fn report_panics(log: impl Fn(PanicEvent<'_>) + Send + Sync + 'static, then: AfterPanic) {
    report_cleaned_panics(str::to_owned, log, then);
}

/// [`report_panics`] for a process that keeps something out of the texts: the log, the dump server and the report on
/// stderr of [`AfterPanic::PreviousHook`] get what `clean` makes of them. `clean` must not panic either.
pub fn report_cleaned_panics(
    clean: fn(&str) -> String,
    log: impl Fn(PanicEvent<'_>) + Send + Sync + 'static,
    then: AfterPanic,
) {
    let previous = (then == AfterPanic::PreviousHook).then(take_hook);
    set_hook(Box::new(move |info| {
        let text = info.payload_as_str().unwrap_or("panic without message");
        let dump = plan(text);
        let message = &clean(text);
        log(PanicEvent::Panicked {
            message,
            location: info.location().map(ToString::to_string),
            thread: thread::current().name().map(str::to_owned),
            dump,
        });
        if dump == DumpPlan::Asked {
            let begin = Instant::now();
            let outcome = request(message);
            let ms = u64::try_from(begin.elapsed().as_millis()).unwrap_or(u64::MAX);
            log(PanicEvent::DumpEnded { outcome, ms });
        }
        match (&previous, then) {
            // The hook before gets the text as it is and would print it.
            (Some(_), _) if message.as_str() != text => standard_report(info, message),
            (Some(previous), _) => previous(info),
            (None, AfterPanic::Exit(code)) if dump != DumpPlan::Recoverable => process::exit(code),
            (None, _) => {}
        }
    }));
}

/// Writes to stderr what the standard hook writes, with the cleaned text: the thread, the place and the text. Then, as
/// that hook decides by `RUST_BACKTRACE` alone, a backtrace when it is set and not `0`, in full for `full`; otherwise, on
/// the first such report of the process, the note on how to get one. The frames are those of [`Backtrace`], which can
/// differ in detail from the ones the standard hook prints, and a panic in the standard hook does not count for the
/// note. An error of stderr is left alone, as the standard hook does: `eprint!` would panic inside the hook and end the
/// process. So a test that captures its output does not get this report.
fn standard_report(info: &PanicHookInfo<'_>, message: &str) {
    /// Whether the note has yet to be written.
    static FIRST: AtomicBool = AtomicBool::new(true);
    let current = thread::current();
    let name = current.name().unwrap_or("<unnamed>");
    // SAFETY: The call has no arguments and cannot fail.
    let id = unsafe { GetCurrentThreadId() };
    let mut report = format!("thread '{name}' ({id}) panicked");
    if let Some(location) = info.location() {
        report.push_str(&format!(" at {location}"));
    }
    report.push_str(&format!(":\n{message}\n"));
    match env::var_os("RUST_BACKTRACE") {
        Some(asked) if asked != "0" => {
            let backtrace = Backtrace::force_capture();
            if asked == "full" {
                report.push_str(&format!("stack backtrace:\n{backtrace:#}\n"));
            } else {
                report.push_str(&format!(
                    "stack backtrace:\n{backtrace}\nnote: Some details are omitted, run with \
                     `RUST_BACKTRACE=full` for a verbose backtrace.\n"
                ));
            }
        }
        _ => {
            if FIRST.swap(false, Ordering::Relaxed) {
                report.push_str(
                    "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n",
                );
            }
        }
    }
    let _ = io::stderr().lock().write_all(report.as_bytes());
}

/// Runs work whose panics become errors, as [`catch_unwind`] does, and asks for no dump of them. A thread that the work
/// starts is not in the region: its panic is one of its own.
///
/// A panic that ends the process all the same asks for its dump, because no caller gets an error.
pub fn recoverable<T>(work: impl FnOnce() -> T) -> thread::Result<T> {
    REGIONS.set(REGIONS.get() + 1);
    let result = catch_unwind(AssertUnwindSafe(work));
    REGIONS.set(REGIONS.get() - 1);
    result
}

fn plan(message: &str) -> DumpPlan {
    let ends = message == CANNOT_UNWIND;
    // Every other text belongs to a new panic. A region has to see that as well, because the next call may be the second
    // one for a panic that ends the process.
    let asked = ASKED.replace(false);
    if REGIONS.get() > 0 && !ends {
        return DumpPlan::Recoverable;
    }
    if asked && ends {
        return DumpPlan::AlreadyAsked;
    }
    if LINK.address().is_none() {
        return DumpPlan::NoChannel;
    }
    let more = |count: u32| (count < PANIC_DUMPS_MAX).then_some(count + 1);
    if DUMPS
        .try_update(Ordering::Relaxed, Ordering::Relaxed, more)
        .is_err()
    {
        return DumpPlan::LimitReached;
    }
    ASKED.set(true);
    DumpPlan::Asked
}

/// The registers of a thread. The structure needs this alignment, which the binding leaves out.
#[repr(C, align(16))]
struct Registers(CONTEXT);

/// Asks for a dump of this thread over a connection of its own: the waiting one belongs to a crash.
fn request(message: &str) -> DumpOutcome {
    let Some(address) = LINK.address() else {
        return DumpOutcome::NoChannel;
    };
    let mut registers = Registers(CONTEXT::default());
    // SAFETY: The structure is live, writable and aligned to 16 bytes.
    unsafe { RtlCaptureContext(&mut registers.0) };
    let mut record = EXCEPTION_RECORD {
        ExceptionCode: PANIC_DUMP_CODE.cast_signed(),
        ExceptionAddress: ptr::with_exposed_provenance_mut(registers.0.Rip as usize),
        ..Default::default()
    };
    // The server reads the three structures from this process until its answer.
    let pointers = EXCEPTION_POINTERS {
        ExceptionRecord: &mut record,
        ContextRecord: &mut registers.0,
    };
    // SAFETY: The call has no conditions.
    let thread_id = unsafe { GetCurrentThreadId() };
    let announcement = announcement(
        Trigger::PanicHook,
        process::id(),
        thread_id,
        PANIC_DUMP_CODE,
    );
    let frame = panic_frame(
        &announcement,
        message,
        (&raw const pointers).expose_provenance() as u64,
    );
    ask(address, None, &frame, DUMP_WAIT_MS, drop)
}
