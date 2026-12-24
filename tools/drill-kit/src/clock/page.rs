// SPDX-License-Identifier: GPL-3.0-or-later
//! Strict parsing of what the clock test page shows (docs/dev/shell.md, "The clock test page"), with no UI calls.
use crate::Error;
use std::{collections::BTreeMap, str::FromStr};

/// The answer beside a button. The number is that of the press; a new page begins at 1 again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The button was not pressed since the page was loaded.
    None,
    Waiting(u32),
    Given(u32, String),
    /// The error with its code first.
    Failed(u32, String),
}
impl Answer {
    pub fn press(&self) -> u32 {
        match self {
            Self::None => 0,
            Self::Waiting(press) | Self::Given(press, _) | Self::Failed(press, _) => *press,
        }
    }
}
pub fn answer(text: &str) -> Result<Answer, Error> {
    let wrong = || Error::data("answer of the clock page", "none, or N: and an answer");
    if text == "none" {
        return Ok(Answer::None);
    }
    let (press, said) = text.split_once(": ").ok_or_else(wrong)?;
    let press = press
        .parse()
        .ok()
        .filter(|press| *press > 0)
        .ok_or_else(wrong)?;
    Ok(match (said, said.strip_prefix("failed: ")) {
        ("", _) => return Err(wrong()),
        ("waiting", _) => Answer::Waiting(press),
        (_, Some(error)) => Answer::Failed(press, error.into()),
        (_, None) => Answer::Given(press, said.into()),
    })
}

/// The values of a text such as `name 1, other 2`, which must have these names and no other.
struct Fields<'a>(BTreeMap<&'a str, &'a str>);
impl<'a> Fields<'a> {
    fn of(text: &'a str, names: &[&str]) -> Result<Self, Error> {
        let fields: Option<BTreeMap<_, _>> =
            text.split(", ").map(|part| part.split_once(' ')).collect();
        fields
            .filter(|fields| {
                fields.len() == names.len() && names.iter().all(|name| fields.contains_key(name))
            })
            .map(Self)
            .ok_or_else(|| Error::data("reading of the clock page", "the named values"))
    }
    fn get<T: FromStr>(&self, name: &str) -> Result<T, Error> {
        self.0[name]
            .parse()
            .map_err(|_| Error::data("reading of the clock page", "a number in each value"))
    }
}

/// What the page counted while it read one place again and again for 30 s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub attempts: u64,
    pub accepted: u64,
    /// Accepted records with another number than the accepted one before.
    pub different: u64,
    pub bad_sequence: u64,
    /// The sequence numbers were equal and the checksum was wrong.
    pub bad_checksum: u64,
    /// A wrong magic, version, size or reserved field.
    pub bad_other: u64,
    /// Accepted records with a field that the pattern of their number does not have.
    pub misfits: u64,
}
pub fn tally(text: &str) -> Result<Tally, Error> {
    let names = [
        "attempts",
        "accepted",
        "different",
        "badSequence",
        "badChecksum",
        "badOther",
        "misfits",
    ];
    let fields = Fields::of(text, &names)?;
    Ok(Tally {
        attempts: fields.get("attempts")?,
        accepted: fields.get("accepted")?,
        different: fields.get("different")?,
        bad_sequence: fields.get("badSequence")?,
        bad_checksum: fields.get("badChecksum")?,
        bad_other: fields.get("badOther")?,
        misfits: fields.get("misfits")?,
    })
}

/// What the page computed at a press of `read`: the playhead at `counter`, its own idea of the system's counter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Read {
    pub counter: f64,
    pub playhead: f64,
    pub round_trip_us: f64,
}
/// `None` if the page had no record at the press. Every other failure is an error.
pub fn read(answer: &Answer) -> Result<Option<Read>, Error> {
    let text = match answer {
        Answer::Given(_, text) => text,
        Answer::Failed(_, error) if error == "Error: there is no record" => return Ok(None),
        _ => {
            return Err(Error::data(
                "answer of the clock page",
                "a reading, or that there is no record",
            ));
        }
    };
    let names = [
        "anchorTimelineFrame",
        "anchorQpc",
        "qpcFrequency",
        "rate",
        "counter",
        "playhead",
        "roundTripUs",
    ];
    let fields = Fields::of(text, &names)?;
    let read = Read {
        counter: fields.get("counter")?,
        playhead: fields.get("playhead")?,
        round_trip_us: fields.get("roundTripUs")?,
    };
    if [read.counter, read.playhead, read.round_trip_us]
        .iter()
        .all(|value| value.is_finite())
    {
        Ok(Some(read))
    } else {
        Err(Error::data("reading of the clock page", "finite numbers"))
    }
}

/// The number and the epoch of the last record of a source, or `None` before its first one.
pub type Last = Option<(u32, u32)>;
pub fn last(text: &str) -> Result<Last, Error> {
    if text == "none" {
        return Ok(None);
    }
    let fields = Fields::of(text, &["sequence", "epoch"])?;
    Ok(Some((fields.get("sequence")?, fields.get("epoch")?)))
}

/// The milliseconds since the last good read of a source.
pub fn age(text: &str) -> Result<u64, Error> {
    let age = text.strip_suffix(" ms").and_then(|age| age.parse().ok());
    age.ok_or_else(|| Error::data("reading of the clock page", "a number of ms"))
}

/// The handle that `diag.clockMapping` made for the writer, and the process that it counts in.
pub fn mapping(text: &str) -> Result<(String, u32), Error> {
    let answer: Option<utai_protocol::types::ClockMapping> = serde_json::from_str(text).ok();
    answer
        .filter(|answer| answer.handle.parse::<usize>().is_ok())
        .map(|answer| (answer.handle, answer.writer_pid))
        .ok_or_else(|| Error::data("answer of the clock page", "a clock mapping"))
}
