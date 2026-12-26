// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    fmt, io, thread,
    time::{Duration, Instant},
};
use utai_protocol::types::ErrorObject;

pub type Result<T> = std::result::Result<T, Error>;

/// How long a test or a step of a run waits for something that has to come. It is there for a hang and decides nothing
/// else, however busy the machine is (docs/dev/ci.md).
pub const HANG: Duration = Duration::from_secs(90);

/// Errors contain context and codes, never OS error text or data values.
#[derive(Clone, Debug)]
pub struct Error {
    pub step: Box<str>,
    pub waiting_for: Box<str>,
    pub elapsed: Duration,
    pub limit: Duration,
    pub detail: String,
    pub code: Option<String>,
    /// Set only by an expired deadline, so that a caller can tell a timeout without reading the text.
    pub timed_out: bool,
}
impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "{}: waiting for {} for {:.3}s (limit {:.3}s): {}",
            self.step,
            self.waiting_for,
            self.elapsed.as_secs_f64(),
            self.limit.as_secs_f64(),
            self.detail
        )
    }
}
impl std::error::Error for Error {}

/// A single absolute deadline, passed through every sub-operation of a wait.
#[derive(Clone, Debug)]
pub struct Deadline {
    pub step: String,
    pub waiting_for: String,
    start: Instant,
    until: Instant,
}
impl Deadline {
    pub fn after(step: &str, waiting_for: &str, limit: Duration) -> Self {
        let start = Instant::now();
        // An unrepresentable duration is already expired, never unbounded.
        let until = start.checked_add(limit).unwrap_or(start);
        Self {
            step: step.into(),
            waiting_for: waiting_for.into(),
            start,
            until,
        }
    }
    pub fn capped(&self, step: &str, waiting_for: &str, limit: Duration) -> Self {
        let mut next = Self::after(step, waiting_for, limit);
        next.until = next.until.min(self.until);
        next
    }
    pub fn until(&self) -> Instant {
        self.until
    }
    pub fn remaining(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }
    pub fn check(&self) -> Result<()> {
        if Instant::now() >= self.until {
            Err(Error {
                timed_out: true,
                ..self.fail("deadline reached")
            })
        } else {
            Ok(())
        }
    }
    pub fn pause(&self) -> Result<()> {
        self.check()?;
        thread::sleep(self.remaining().min(Duration::from_millis(10)));
        Ok(())
    }
    pub fn fail(&self, detail: impl Into<String>) -> Error {
        Error {
            step: self.step.clone().into_boxed_str(),
            waiting_for: self.waiting_for.clone().into_boxed_str(),
            elapsed: self.start.elapsed(),
            limit: self.until.duration_since(self.start),
            detail: detail.into(),
            code: None,
            timed_out: false,
        }
    }
    pub fn os(&self, call: &str, error: io::Error) -> Error {
        self.fail(match error.raw_os_error() {
            Some(number) => format!("{call}: Win32 {number}"),
            None => format!("{call}: I/O kind {:?}", error.kind()),
        })
    }
    pub fn coded(&self, error: &ErrorObject) -> Error {
        let mut result = self.fail(error.code.clone());
        if let Some(number) = error
            .params
            .get("os_error")
            .and_then(serde_json::Value::as_u64)
        {
            // IPC's detail starts with the call, followed by a colon. Never include its OS text.
            let call = error
                .params
                .get("call")
                .and_then(serde_json::Value::as_str)
                .or_else(|| error.english_detail.split(':').next())
                .filter(|call| {
                    call.len() <= 64
                        && call
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || ch == ' ' || ch == '_')
                })
                .unwrap_or("IPC operation");
            result.detail = format!("{}: {call}: Win32 {number}", error.code);
        }
        result.code = Some(error.code.clone());
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_expired_deadline_is_a_timeout() {
        let expired = Deadline::after("step", "answer", Duration::ZERO);
        assert!(expired.check().unwrap_err().timed_out);
        assert!(!expired.fail("deadline reached").timed_out);
    }
}
