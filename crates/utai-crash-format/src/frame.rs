// SPDX-License-Identifier: GPL-3.0-or-later
//! The bytes on the dump server's socket: the announcement as a message of our own and minidumper's crash request right
//! after it. A client sends both in one call, so that the server handles them in order and nothing of another client
//! comes between.
//!
//! Each part begins with minidumper's header, its kind and the size of what follows as two `u32`. The kinds and the
//! request are those of minidumper 0.11.0 on Windows, which keeps them private; the tests of the client, which run
//! against the real server, show a version that changes them.
use crate::{
    ANNOUNCEMENT_BYTES, ANNOUNCEMENT_TEXT_MAX, Announcement,
    bytes::{put, put_u32, put_u64, u32_at},
};

/// The kind of an announcement on the socket. The server hands every kind from 4 on to the guardian and takes the lower
/// ones for its own messages.
pub const ANNOUNCEMENT_FRAME_KIND: u32 = 5;
/// The kind with which the server hands an announcement to the guardian: 4 less than on the socket.
pub const ANNOUNCEMENT_MESSAGE_KIND: u32 = 1;
/// minidumper's crash request with its header.
pub const CRASH_REQUEST_BYTES: usize = HEADER_BYTES + 20;
/// All that a crash sends.
pub const CRASH_FRAME_BYTES: usize = HEADER_BYTES + ANNOUNCEMENT_BYTES + CRASH_REQUEST_BYTES;
/// The server's answer to a request.
pub const ACKNOWLEDGEMENT_BYTES: usize = HEADER_BYTES;

const HEADER_BYTES: usize = 8;
const CRASH_REQUEST_KIND: u32 = 0;
const ACKNOWLEDGEMENT_KIND: u32 = 1;

fn header(kind: u32, size: usize) -> [u8; HEADER_BYTES] {
    let mut bytes = [0; HEADER_BYTES];
    put_u32(&mut bytes, 0, kind);
    put_u32(&mut bytes, 4, size as u32);
    bytes
}

/// What a crash sends: an announcement without text, and the request for the same process, thread and code.
/// `exception_pointers` is the address of the `EXCEPTION_POINTERS` in the memory of the process. Allocates nothing.
pub fn crash_frame(
    announcement: &Announcement,
    exception_pointers: u64,
) -> [u8; CRASH_FRAME_BYTES] {
    let mut bytes = [0; CRASH_FRAME_BYTES];
    put(
        &mut bytes,
        0,
        &header(ANNOUNCEMENT_FRAME_KIND, ANNOUNCEMENT_BYTES),
    );
    put(&mut bytes, HEADER_BYTES, &announcement.header(0));
    put(
        &mut bytes,
        HEADER_BYTES + ANNOUNCEMENT_BYTES,
        &request_of(announcement, exception_pointers),
    );
    bytes
}

/// What a panic sends: as [`crash_frame`], with the text of the panic.
pub fn panic_frame(announcement: &Announcement, text: &str, exception_pointers: u64) -> Vec<u8> {
    let mut bytes = announcement_message(announcement, text);
    bytes.extend(request_of(announcement, exception_pointers));
    bytes
}

/// An announcement alone, with its header. A text that is too long is cut between two characters.
pub fn announcement_message(announcement: &Announcement, text: &str) -> Vec<u8> {
    let text = text
        .get(..text.floor_char_boundary(ANNOUNCEMENT_TEXT_MAX))
        .unwrap_or_default();
    let mut bytes = header(ANNOUNCEMENT_FRAME_KIND, ANNOUNCEMENT_BYTES + text.len()).to_vec();
    bytes.extend(announcement.header(text.len() as u32));
    bytes.extend(text.as_bytes());
    bytes
}

fn request_of(announcement: &Announcement, exception_pointers: u64) -> [u8; CRASH_REQUEST_BYTES] {
    crash_request(
        exception_pointers,
        announcement.pid,
        announcement.thread_id,
        announcement.exception_code,
    )
}

/// minidumper's crash request alone, with its header.
pub fn crash_request(
    exception_pointers: u64,
    pid: u32,
    thread_id: u32,
    exception_code: u32,
) -> [u8; CRASH_REQUEST_BYTES] {
    let mut bytes = [0; CRASH_REQUEST_BYTES];
    put(
        &mut bytes,
        0,
        &header(CRASH_REQUEST_KIND, CRASH_REQUEST_BYTES - HEADER_BYTES),
    );
    put_u64(&mut bytes, 8, exception_pointers);
    put_u32(&mut bytes, 16, pid);
    put_u32(&mut bytes, 20, thread_id);
    put_u32(&mut bytes, 24, exception_code);
    bytes
}

/// Whether the server's answer acknowledges a request. It says that the server dealt with the request, not that a dump
/// was written: minidumper acknowledges a dump that failed as well.
pub fn is_acknowledgement(answer: &[u8; ACKNOWLEDGEMENT_BYTES]) -> bool {
    u32_at(answer, 0) == Some(ACKNOWLEDGEMENT_KIND) && u32_at(answer, 4) == Some(0)
}
