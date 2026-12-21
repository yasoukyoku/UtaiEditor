// SPDX-License-Identifier: GPL-3.0-or-later
//! What the parts of crash capture agree on, byte for byte (docs/dev/crash-capture.md).
//!
//! - [`Announcement`] and the frames: what a process sends to the guardian's dump server.
//! - [`stem`] and [`parse_stem`]: the names of the files of one crash.
//! - [`read_dump`]: the few facts that a dump holds about its process.
//! - [`Trigger`] and [`DumpAbsence`]: what asked for a dump, and why one is missing, with the contract's names.
//!
//! The guardian and the programs can come from different builds, because the guardian lies outside the folder of a
//! version. So the layouts are stable: fields are only added at the end, a reader accepts more than it knows, and fixed
//! bytes in the tests hold every offset.
//!
//! The crate has no dependency, no `unsafe` and no call to Windows. No input may make it panic, because [`crash_frame`]
//! runs inside a crash and the guardian reads what other processes sent and wrote. Clippy refuses `unwrap`, `expect`,
//! `panic!` and indexing here; arithmetic and allocation it does not check.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unwrap_used
    )
)]

mod announce;
mod bytes;
mod dump;
mod frame;
mod name;
mod outcome;

pub use announce::{
    ANNOUNCEMENT_BYTES, ANNOUNCEMENT_TEXT_MAX, ANNOUNCEMENT_VERSION, Announcement,
    AnnouncementError,
};
pub use dump::{DUMP_MAX_BYTES, DumpFacts, read_dump};
pub use frame::{
    ACKNOWLEDGEMENT_BYTES, ANNOUNCEMENT_FRAME_KIND, ANNOUNCEMENT_MESSAGE_KIND, CRASH_FRAME_BYTES,
    CRASH_REQUEST_BYTES, announcement_message, crash_frame, crash_request, is_acknowledgement,
    panic_frame,
};
pub use name::{
    DUMP_SUFFIX, DumpName, PART_SUFFIX, RECORD_SUFFIX, TICKS_PER_MS, filetime, parse_stem, stem,
};
pub use outcome::{DumpAbsence, Trigger};

/// The exception code of a dump that a panic asked for. It is not a code of Windows, so the dump alone tells a panic
/// from a crash.
pub const PANIC_DUMP_CODE: u32 = 0x2055_0020;

/// The most dumps that one process gets for panics (provisional). A process that panics again and again would otherwise
/// push older dumps out of the crash folder. The dump of a crash is never refused for it.
pub const PANIC_DUMPS_MAX: u32 = 4;

/// The longest path of the dump server's socket in bytes, without the NUL. minidumper refuses a longer one; Windows
/// itself takes one byte more.
pub const SOCKET_PATH_MAX_BYTES: usize = 107;
