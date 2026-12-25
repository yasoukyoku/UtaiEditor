// SPDX-License-Identifier: GPL-3.0-or-later
//! Strict parsing of the slice page's reading text, with no UI calls.
use crate::Error;
use serde_json::Value;
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub id: String,
    pub kind: String,
    pub params: Value,
}
pub fn window(text: &str) -> Result<Window, Error> {
    let mut parts = text.splitn(3, ' ');
    let id = parts.next().unwrap_or("");
    let kind = parts.next().unwrap_or("");
    let params = parts.next().unwrap_or("");
    let numbered = id.strip_prefix('w').is_some_and(|value| {
        !value.is_empty()
            && value.bytes().all(|byte| byte.is_ascii_digit())
            && value.parse::<u32>().is_ok_and(|value| value >= 2)
    });
    if !(id == "main" || numbered)
        || kind.is_empty()
        || !kind
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(Error::data(
            "window reading",
            "window id, kind and JSON object",
        ));
    }
    let params: Value = serde_json::from_str(params)
        .map_err(|_| Error::data("window reading", "JSON parameters"))?;
    if !params.is_object() {
        return Err(Error::data("window reading", "object parameters"));
    }
    Ok(Window {
        id: id.into(),
        kind: kind.into(),
        params,
    })
}
#[derive(Clone, Debug, PartialEq)]
pub enum Sync {
    Waiting,
    Measured { offset: i64, round_trip_us: u64 },
    Failed { code: String, text: String },
}
pub fn sync(text: &str) -> Result<Sync, Error> {
    if text == "not measured" {
        return Ok(Sync::Waiting);
    }
    if let Some(failure) = text.strip_prefix("failed: ") {
        let (code, text) = failure
            .split_once(": ")
            .ok_or_else(|| Error::data("sync reading", "failed code and text"))?;
        if code.is_empty() || text.is_empty() {
            return Err(Error::data("sync reading", "failed code and text"));
        }
        return Ok(Sync::Failed {
            code: code.into(),
            text: text.into(),
        });
    }
    let (offset, round_trip) = text
        .strip_prefix("offset ")
        .and_then(|text| text.split_once(", round trip "))
        .ok_or_else(|| Error::data("sync reading", "offset and round trip"))?;
    let offset = offset
        .parse()
        .map_err(|_| Error::data("sync reading", "integer offset"))?;
    let round_trip_us = round_trip
        .strip_suffix(" us")
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| Error::data("sync reading", "unsigned round trip in us"))?;
    Ok(Sync::Measured {
        offset,
        round_trip_us,
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Playing,
    Stopped,
    Paused,
    Held,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Transport {
    Unknown,
    Known { state: State, frame: u64 },
}
pub fn transport(text: &str) -> Result<Transport, Error> {
    if text == "unknown" {
        return Ok(Transport::Unknown);
    }
    let (state, frame) = text
        .split_once(" at frame ")
        .ok_or_else(|| Error::data("transport reading", "state at frame N"))?;
    let state = match state {
        "playing" => State::Playing,
        "stopped" => State::Stopped,
        "paused" => State::Paused,
        "held" => State::Held,
        _ => return Err(Error::data("transport reading", "known transport state")),
    };
    let frame = frame
        .parse()
        .map_err(|_| Error::data("transport reading", "nonnegative frame"))?;
    Ok(Transport::Known { state, frame })
}
/// A state of audio that the page has heard, or drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    /// On the scale of `verdict::timestamp_ms`, as the times of the logs.
    pub ms: i64,
    pub state: String,
}
/// The readings `engine-heard` and `engine-drawn`, the oldest first.
pub fn heard(text: &str) -> Result<Vec<Heard>, Error> {
    let one = |text: &str| {
        let (at, state) = text.split_once(' ')?;
        let known = matches!(state, "running" | "restarting" | "down");
        // The page writes UTC as Z, and a log as an offset.
        let at = format!("{}+00:00", at.strip_suffix('Z')?);
        let ms = utai_harness::verdict::timestamp_ms(&at).filter(|_| known)?;
        Some(Heard {
            ms,
            state: state.into(),
        })
    };
    let all = text.split(", ").filter(|text| !text.is_empty());
    all.map(one)
        .collect::<Option<_>>()
        .ok_or_else(|| Error::data("audio reading", "times and known states"))
}
#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub state: String,
    pub done: u64,
    pub total: Option<u64>,
}
pub fn task(text: &str) -> Result<Option<Task>, Error> {
    if text == "none" {
        return Ok(None);
    }
    let mut parts = text.split(' ');
    if parts.next() != Some("export") {
        return Err(Error::data("task reading", "export task"));
    }
    let state = parts
        .next()
        .filter(|state| {
            matches!(
                *state,
                "running" | "completed" | "failed" | "cancelled" | "lost"
            )
        })
        .ok_or_else(|| Error::data("task reading", "known export state"))?;
    let (done, total) = parts
        .next()
        .and_then(|value| value.split_once('/'))
        .ok_or_else(|| Error::data("task reading", "DONE/TOTAL"))?;
    if parts.next().is_some() {
        return Err(Error::data("task reading", "no trailing task text"));
    }
    let done = done
        .parse::<u64>()
        .map_err(|_| Error::data("task reading", "nonnegative done"))?;
    let total = if total == "?" {
        None
    } else {
        Some(
            total
                .parse::<u64>()
                .map_err(|_| Error::data("task reading", "nonnegative total"))?,
        )
    };
    if total.is_some_and(|total| done > total) {
        return Err(Error::data("task reading", "done not above total"));
    }
    Ok(Some(Task {
        state: state.into(),
        done,
        total,
    }))
}
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub code: String,
    pub text: String,
}
pub fn failure(text: &str) -> Result<Option<Failure>, Error> {
    if text == "none" {
        return Ok(None);
    }
    let (code, text) = text
        .split_once(": ")
        .ok_or_else(|| Error::data("failure reading", "code and text"))?;
    if code.is_empty()
        || text.is_empty()
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err(Error::data(
            "failure reading",
            "uppercase error code and text",
        ));
    }
    Ok(Some(Failure {
        code: code.into(),
        text: text.into(),
    }))
}
