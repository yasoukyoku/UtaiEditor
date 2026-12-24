// SPDX-License-Identifier: GPL-3.0-or-later
//! The leave of the person who works on this machine, for a run that this person would see or hear. A command that needs
//! it takes the day on which it was given, so that nobody starts such a run by mistake.
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::{SystemInformation::GetLocalTime, Time::SystemTimeToFileTime},
};

/// The name of the argument before the day.
pub const ARGUMENT: &str = "--i-was-told-to";
/// After more days the leave is asked for again. A command that somebody finds in an old text does nothing.
const DAYS: u64 = 7;

/// Only `given` makes one.
pub struct Leave(());
impl Leave {
    /// `date` is the day as YYYY-MM-DD.
    pub fn given(date: &str) -> Result<Self, String> {
        let mut now = SYSTEMTIME::default();
        // SAFETY: A writable time.
        unsafe { GetLocalTime(&mut now) };
        judge(date, day(now.wYear, now.wMonth, now.wDay)).map(Self)
    }
}

fn judge(date: &str, today: Option<u64>) -> Result<(), String> {
    let refused = |reason: &str| Err(format!("{ARGUMENT}: {reason}"));
    let (Some(given), Some(today)) = (parse(date), today) else {
        return refused("a day such as 2020-02-29 is required");
    };
    match today.checked_sub(given) {
        None => refused("the day has not come yet"),
        Some(age) if age > DAYS => refused("the leave is older than a week, so ask again"),
        Some(_) => Ok(()),
    }
}

fn parse(date: &str) -> Option<u64> {
    let parts: Vec<_> = date.split('-').collect();
    if parts.iter().map(|part| part.len()).ne([4, 2, 2])
        || !date
            .bytes()
            .all(|byte| byte == b'-' || byte.is_ascii_digit())
    {
        return None;
    }
    day(
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    )
}

/// The number of the day, or `None` if the calendar has no such day.
fn day(year: u16, month: u16, day: u16) -> Option<u64> {
    let midnight = SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDay: day,
        ..Default::default()
    };
    let mut time = FILETIME::default();
    // SAFETY: A complete time and a writable one.
    let known = unsafe { SystemTimeToFileTime(&midnight, &mut time) } != 0;
    let units = u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    known.then_some(units / (24 * 3600 * 10_000_000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_leave_holds_for_a_week() {
        // The day before was the 29th of February.
        let today = day(2020, 3, 1);
        for (date, good) in [
            ("2020-03-01", true),
            ("2020-02-29", true),
            ("2020-02-24", true),
            ("2020-02-23", true),
            ("2020-02-22", false),
            ("2019-03-01", false),
            ("2020-03-02", false),
            ("2020-04-01", false),
        ] {
            assert_eq!(judge(date, today).is_ok(), good, "{date}");
        }
    }

    #[test]
    fn only_a_whole_day_of_the_calendar_counts() {
        let today = day(2021, 3, 1);
        for wrong in [
            "",
            "today",
            "2021-02-29",
            "2021-02-30",
            "2021-3-1",
            "2021-03-1",
            "21-03-01",
            "2021/03/01",
            "2021-03-01 ",
            "2021-03",
            "2021-03-01-01",
            "+021-03-01",
            "2021-00-01",
            "2021-02-00",
        ] {
            let reason = judge(wrong, today).unwrap_err();
            assert!(reason.contains("is required"), "{wrong}: {reason}");
        }
        assert!(judge("2021-03-01", None).is_err());
    }

    #[test]
    fn today_comes_from_the_clock_of_the_machine() {
        assert!(Leave::given("2020-02-29").is_err());
        let mut now = SYSTEMTIME::default();
        // SAFETY: A writable time.
        unsafe { GetLocalTime(&mut now) };
        let today = format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay);
        // Midnight can come between the two looks at the clock, and yesterday is good too.
        assert!(Leave::given(&today).is_ok());
    }
}
