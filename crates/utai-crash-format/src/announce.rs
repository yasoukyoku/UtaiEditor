// SPDX-License-Identifier: GPL-3.0-or-later
//! The announcement: what a process says about itself before it asks the dump server for a dump. minidumper tells the
//! guardian nothing about who asks, so without an announcement a request is refused.
//!
//! | Offset | Bytes | Field |
//! | --- | --- | --- |
//! | 0 | 4 | version, 1 |
//! | 4 | 4 | trigger: 1 `crashHandler`, 2 `panicHook` |
//! | 8 | 4 | pid |
//! | 12 | 4 | thread id |
//! | 16 | 8 | start time of the process, a FILETIME, as in `proc.started` |
//! | 24 | 8 | time of the request, a FILETIME |
//! | 32 | 4 | exception code |
//! | 36 | 4 | bytes of text, 0 to 4096 |
//! | 40 | | the text of a panic, UTF-8 |
//!
//! All numbers are little-endian. New fields of version 1 come after the text, and a reader ignores what it does not
//! know.
use crate::{
    Trigger,
    bytes::{put_u32, put_u64, u32_at, u64_at},
};
use std::{error::Error, fmt};

pub const ANNOUNCEMENT_VERSION: u32 = 1;
/// The announcement without its text.
pub const ANNOUNCEMENT_BYTES: usize = 40;
/// The most bytes of text. A longer text of a panic is cut before the character that does not fit.
pub const ANNOUNCEMENT_TEXT_MAX: usize = 4096;

const VERSION: usize = 0;
const TRIGGER: usize = 4;
const PID: usize = 8;
const THREAD_ID: usize = 12;
const PROCESS_START_TIME: usize = 16;
const REQUEST_TIME: usize = 24;
const EXCEPTION_CODE: usize = 32;
const TEXT_LENGTH: usize = 36;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Announcement {
    pub trigger: Trigger,
    pub pid: u32,
    /// The thread that crashed or panicked.
    pub thread_id: u32,
    /// With the pid it names one process, because Windows gives a pid again.
    pub process_start_time: u64,
    /// The time in the name of the dump.
    pub request_time: u64,
    /// The code of the exception, [`PANIC_DUMP_CODE`](crate::PANIC_DUMP_CODE) for a panic.
    pub exception_code: u32,
}

impl Announcement {
    /// The fixed part, which says that `text_bytes` bytes of text follow. Allocates nothing.
    pub(crate) fn header(&self, text_bytes: u32) -> [u8; ANNOUNCEMENT_BYTES] {
        let mut bytes = [0; ANNOUNCEMENT_BYTES];
        put_u32(&mut bytes, VERSION, ANNOUNCEMENT_VERSION);
        put_u32(&mut bytes, TRIGGER, self.trigger.code());
        put_u32(&mut bytes, PID, self.pid);
        put_u32(&mut bytes, THREAD_ID, self.thread_id);
        put_u64(&mut bytes, PROCESS_START_TIME, self.process_start_time);
        put_u64(&mut bytes, REQUEST_TIME, self.request_time);
        put_u32(&mut bytes, EXCEPTION_CODE, self.exception_code);
        put_u32(&mut bytes, TEXT_LENGTH, text_bytes);
        bytes
    }

    /// Reads what the dump server got as one message. Bytes of the text that are not UTF-8 become the replacement
    /// character: they are no reason to lose a dump.
    pub fn decode(bytes: &[u8]) -> Result<(Self, String), AnnouncementError> {
        let number = |offset| u32_at(bytes, offset).ok_or(AnnouncementError::Truncated);
        let time = |offset| u64_at(bytes, offset).ok_or(AnnouncementError::Truncated);
        let version = number(VERSION)?;
        if version != ANNOUNCEMENT_VERSION {
            return Err(AnnouncementError::Version(version));
        }
        let trigger = number(TRIGGER)?;
        let announcement = Self {
            trigger: Trigger::from_code(trigger).ok_or(AnnouncementError::Trigger(trigger))?,
            pid: number(PID)?,
            thread_id: number(THREAD_ID)?,
            process_start_time: time(PROCESS_START_TIME)?,
            request_time: time(REQUEST_TIME)?,
            exception_code: number(EXCEPTION_CODE)?,
        };
        let length = number(TEXT_LENGTH)?;
        if length as usize > ANNOUNCEMENT_TEXT_MAX {
            return Err(AnnouncementError::TextTooLong(length));
        }
        let text = bytes
            .get(ANNOUNCEMENT_BYTES..ANNOUNCEMENT_BYTES + length as usize)
            .ok_or(AnnouncementError::Truncated)?;
        Ok((announcement, String::from_utf8_lossy(text).into_owned()))
    }
}

/// Why an announcement could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnouncementError {
    Truncated,
    Version(u32),
    Trigger(u32),
    TextTooLong(u32),
}

impl fmt::Display for AnnouncementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the announcement is cut"),
            Self::Version(version) => {
                write!(f, "the announcement has the unknown version {version}")
            }
            Self::Trigger(code) => write!(f, "the announcement has the unknown trigger {code}"),
            Self::TextTooLong(bytes) => write!(f, "the announcement names {bytes} bytes of text"),
        }
    }
}

impl Error for AnnouncementError {}
