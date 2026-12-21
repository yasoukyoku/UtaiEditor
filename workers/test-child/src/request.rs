// SPDX-License-Identifier: GPL-3.0-or-later
//! `requestDump`: asks the dump server for dumps of a process that lives on, as a panic does, and can say something
//! untrue about the process or nothing at all, so that a test sees what the server refuses.
use crate::{connect, crash};
use std::{
    env, io, process, thread,
    time::{Duration, SystemTime},
};
use utai_crash::{Connection, DUMP_WAIT_MS, SOCKET_VARIABLE};
use utai_crash_format::{
    Announcement, PANIC_DUMP_CODE, Trigger, crash_frame, crash_request, filetime, panic_frame,
};
use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;

/// The request carries no exception pointers: nothing crashed.
const NO_POINTERS: u64 = 0;

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    /// What the announcement names as the reason.
    trigger: Trigger,
    /// The process that the request names. `None`: this one, as it is.
    pid: Option<u32>,
    start: Option<u64>,
    count: u32,
    /// Leaves the announcement out.
    silent: bool,
    /// How long the process stays after its last request.
    stay: Duration,
    exit: u32,
}

pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        trigger: Trigger::PanicHook,
        pid: None,
        start: None,
        count: 1,
        silent: false,
        stay: Duration::ZERO,
        exit: 0,
    };
    while let Some(option) = args.next() {
        if option == "--silent" {
            options.silent = true;
            continue;
        }
        let value = args.next().ok_or("requestDump option needs a value")?;
        let bad = |_| format!("{option} cannot be {value}");
        match option.as_str() {
            "--trigger" => {
                options.trigger = Trigger::ALL
                    .into_iter()
                    .find(|trigger| trigger.name() == value)
                    .ok_or_else(|| format!("no request has the trigger {value}"))?;
            }
            "--pid" => options.pid = Some(value.parse().map_err(bad)?),
            "--start" => options.start = Some(value.parse().map_err(bad)?),
            "--count" => options.count = value.parse().map_err(bad)?,
            "--exit-after-ms" => options.stay = connect::timer(&value)?,
            "--exit" => options.exit = crate::number(&value)?,
            _ => return Err(format!("requestDump has no option {option}")),
        }
    }
    Ok(options)
}

/// Sends the requests one after the other, each over a connection of its own, and ends the process.
pub fn run(options: &Options) -> io::Result<()> {
    let path = env::var_os(SOCKET_VARIABLE)
        .ok_or_else(|| io::Error::other(format!("{SOCKET_VARIABLE} is not set")))?;
    crash::announce(&"requestDump");
    for _ in 0..options.count {
        let frame = frame(options)?;
        let connection = Connection::connect(&path).map_err(io::Error::from_raw_os_error)?;
        println!("dump {}", connection.request(&frame, DUMP_WAIT_MS).name());
    }
    thread::sleep(options.stay);
    process::exit(options.exit.cast_signed());
}

fn frame(options: &Options) -> io::Result<Vec<u8>> {
    let announcement = Announcement {
        trigger: options.trigger,
        pid: options.pid.unwrap_or_else(process::id),
        thread_id: crash::thread_id(),
        process_start_time: match options.start {
            Some(start) => start,
            None => connect::own_creation_time()?,
        },
        request_time: filetime(SystemTime::now()),
        exception_code: match options.trigger {
            Trigger::CrashHandler => EXCEPTION_ACCESS_VIOLATION.cast_unsigned(),
            Trigger::PanicHook => PANIC_DUMP_CODE,
        },
    };
    Ok(match options.trigger {
        _ if options.silent => crash_request(
            NO_POINTERS,
            announcement.pid,
            announcement.thread_id,
            announcement.exception_code,
        )
        .into(),
        Trigger::CrashHandler => crash_frame(&announcement, NO_POINTERS).into(),
        Trigger::PanicHook => panic_frame(&announcement, "requestDump", NO_POINTERS),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(words: &str) -> Result<Options, String> {
        parse(words.split_whitespace().map(String::from))
    }

    #[test]
    fn without_options_the_request_is_that_of_a_panic() {
        let options = parsed("").unwrap();
        assert_eq!(options.trigger, Trigger::PanicHook);
        assert_eq!((options.pid, options.start), (None, None));
        assert_eq!((options.count, options.silent, options.exit), (1, false, 0));
        assert_eq!(options.stay, Duration::ZERO);
        let options = parsed("--exit-after-ms 300 --exit 7").unwrap();
        assert_eq!(
            (options.stay, options.exit),
            (Duration::from_millis(300), 7)
        );
    }

    #[test]
    fn bad_options_are_refused() {
        for words in [
            "--trigger",
            "--trigger abort",
            "--pid x",
            "--start -1",
            "--count x",
            "--exit 0xx",
            "--exit-after-ms x",
            "--code 1",
        ] {
            assert!(parsed(words).is_err(), "{words}");
        }
    }
}
