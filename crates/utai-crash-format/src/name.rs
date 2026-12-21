// SPDX-License-Identifier: GPL-3.0-or-later
//! The names of the files of one crash: `<instance>-<YYYYMMDDTHHMMSSmmmZ>-<pid>` and a suffix, for example
//! `core-20261221T060158730Z-9332.dmp`.
use std::time::{SystemTime, UNIX_EPOCH};

/// The longest instance name in bytes.
const NAME_BYTES: usize = 32;
/// The dump.
pub const DUMP_SUFFIX: &str = ".dmp";
/// The guardian's record of the crash.
pub const RECORD_SUFFIX: &str = ".json";
/// Added to the name of a file while it is being written. A file without it is whole.
pub const PART_SUFFIX: &str = ".part";
/// The FILETIME steps of one millisecond, the smallest step of a file name. A writer that finds its name taken moves on
/// by this much and never replaces a file.
pub const TICKS_PER_MS: u64 = 10_000;

const TICKS_PER_SECOND: u64 = 1000 * TICKS_PER_MS;
const TICKS_PER_DAY: u64 = 24 * 60 * 60 * TICKS_PER_SECOND;
/// 1970-01-01 as a FILETIME, which counts from 1601-01-01.
const UNIX_EPOCH_TICKS: u64 = 134_774 * TICKS_PER_DAY;
/// The last millisecond of the year 9999, the last one with a year of four digits.
const LAST_TICKS: u64 = 2_650_467_743_999_990_000;
/// Days from 0000-03-01 to 1601-01-01 in the Gregorian calendar.
const MARCH_ERA_DAYS: u64 = 584_694;
const TIME_LENGTH: usize = "YYYYMMDDTHHMMSSmmmZ".len();

/// The parts of a file name without its suffix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DumpName {
    pub instance: String,
    /// Whole milliseconds, as a FILETIME.
    pub filetime: u64,
    pub pid: u32,
}

/// Whether the text is an instance name that is safe in a file name: 1 to 32 characters of `A-Z a-z 0-9 _ -`.
fn is_instance_name(name: &str) -> bool {
    (1..=NAME_BYTES).contains(&name.len()) && name.bytes().all(is_name_byte)
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

/// The name of the files of one crash, without a suffix. `filetime` is the time of the request; the name holds whole
/// milliseconds.
///
/// Whatever the instance is, the result is one file name that [`parse_stem`] reads: every character outside
/// `A-Z a-z 0-9 _ -` becomes `_`, the 33rd and later ones go, and an empty instance becomes `unknown`. A time after the
/// year 9999 becomes its last millisecond.
pub fn stem(instance: &str, filetime: u64, pid: u32) -> String {
    let mut name: String = instance
        .chars()
        .take(NAME_BYTES)
        .map(|c| match u8::try_from(c) {
            Ok(byte) if is_name_byte(byte) => c,
            _ => '_',
        })
        .collect();
    if name.is_empty() {
        name.push_str("unknown");
    }
    let ticks = filetime.min(LAST_TICKS);
    let (year, month, day) = date(ticks / TICKS_PER_DAY);
    let ms = ticks % TICKS_PER_DAY / TICKS_PER_MS;
    let (hour, minute, second) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    format!(
        "{name}-{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}{:03}Z-{pid}",
        ms % 1000
    )
}

/// Reads a name back that [`stem`] wrote, from the right, because an instance may hold a `-`. Anything else is `None`,
/// so that nothing but a file of ours is taken for one.
pub fn parse_stem(text: &str) -> Option<DumpName> {
    let mut parts = text.rsplitn(3, '-');
    let (pid, time, instance) = (parts.next()?, parts.next()?, parts.next()?);
    if !is_instance_name(instance) || time.len() != TIME_LENGTH {
        return None;
    }
    let number = |from: usize, to: usize| {
        let digits = time.get(from..to)?;
        digits.parse::<u64>().ok()
    };
    let days = days(number(0, 4)?, number(4, 6)?, number(6, 8)?)?;
    let ms =
        ((number(9, 11)? * 60 + number(11, 13)?) * 60 + number(13, 15)?) * 1000 + number(15, 18)?;
    let name = DumpName {
        instance: instance.to_owned(),
        filetime: days * TICKS_PER_DAY + ms * TICKS_PER_MS,
        pid: pid.parse().ok()?,
    };
    // Written again it must be the same text. That refuses a sign, a leading zero, the 31st of a short month, a 25th
    // hour and every other character at the wrong place.
    (stem(&name.instance, name.filetime, name.pid) == text).then_some(name)
}

/// A time as a FILETIME: steps of 100 ns since 1601-01-01 UTC.
pub fn filetime(time: SystemTime) -> u64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => UNIX_EPOCH_TICKS.saturating_add(ticks(after)),
        Err(before) => UNIX_EPOCH_TICKS.saturating_sub(ticks(before.duration())),
    }
}

fn ticks(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_nanos() / 100).unwrap_or(u64::MAX)
}

/// Year, month and day of a day since 1601-01-01. Counts in eras of 400 years whose years begin on 1 March, so that the
/// leap day is a year's last day.
fn date(days: u64) -> (u64, u64, u64) {
    let days = days + MARCH_ERA_DAYS;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    (
        era * 400 + year + u64::from(month >= 10),
        if month < 10 { month + 3 } else { month - 9 },
        day - (153 * month + 2) / 5 + 1,
    )
}

/// The day since 1601-01-01 of a date from the year 1601 on. A day that its month lacks counts on into the next month.
fn days(year: u64, month: u64, day: u64) -> Option<u64> {
    if year < 1601 || !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let (era, year) = (year / 400, year % 400);
    let day = 365 * year + year / 4 - year / 100 + (153 * month + 2) / 5 + day - 1;
    Some(era * 146_097 + day - MARCH_ERA_DAYS)
}
