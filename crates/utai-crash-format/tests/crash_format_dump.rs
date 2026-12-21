// SPDX-License-Identifier: GPL-3.0-or-later
//! The dump reader against a small dump of fixed bytes and against the ways in which a dump can be broken. The tests of
//! `utai-crash` read dumps of real processes.
mod support;
use std::io::{self, Cursor, ErrorKind, Read, Seek, SeekFrom};
use support::bytes;
use utai_crash_format::*;

/// Two threads, 9336 with a stack and 9340 without one, and an access violation of the first in the process 9332.
const DUMP: &str = "
    ; 0: MINIDUMP_HEADER
    4d 44 4d 50              ; MDMP
    93 a7 12 34              ; version, whose high half is the writer's own
    06 00 00 00  20 00 00 00 ; 6 streams, directory at 32
    00 00 00 00  00 00 00 00 ; checksum, time
    00 00 00 00 00 00 00 00  ; flags
    ; 32: the directory: type, size, place
    03 00 00 00  64 00 00 00  68 00 00 00  ; threads
    06 00 00 00  a8 00 00 00  cc 00 00 00  ; exception
    0f 00 00 00  18 00 00 00  74 01 00 00  ; process
    05 00 00 00  14 00 00 00  8c 01 00 00  ; memory
    18 00 00 00  08 00 00 00  a0 01 00 00  ; a type that the reader does not know
    00 00 00 00  00 00 00 00  00 00 00 00  ; unused
    ; 104: MINIDUMP_THREAD_LIST
    02 00 00 00
    78 24 00 00  00 00 00 00  20 00 00 00  00 00 00 00  ; thread 9336
    00 10 00 00 d0 00 00 00                             ; its environment block
    00 f0 0f 00 d0 00 00 00  10 00 00 00  b0 01 00 00   ; 16 bytes of stack at 432
    08 00 00 00  a0 01 00 00                            ; 8 bytes for the registers at 416
    7c 24 00 00  00 00 00 00  20 00 00 00  00 00 00 00  ; thread 9340
    00 20 00 00 d0 00 00 00
    00 00 00 00 00 00 00 00  00 00 00 00  00 00 00 00   ; no stack
    08 00 00 00  a8 01 00 00                            ; registers at 424
    ; 204: MINIDUMP_EXCEPTION_STREAM
    78 24 00 00  00 00 00 00                            ; thread 9336
    05 00 00 c0  00 00 00 00                            ; access violation
    00 00 00 00 00 00 00 00  c6 93 46 a6 f7 7f 00 00    ; no inner exception, address
    02 00 00 00  00 00 00 00                            ; two parameters
    01 00 00 00 00 00 00 00  08 00 00 00 00 00 00 00
    00 00 00 00 00 00 00 00  00 00 00 00 00 00 00 00
    00 00 00 00 00 00 00 00  00 00 00 00 00 00 00 00
    00 00 00 00 00 00 00 00  00 00 00 00 00 00 00 00
    00 00 00 00 00 00 00 00  00 00 00 00 00 00 00 00
    00 00 00 00 00 00 00 00  00 00 00 00 00 00 00 00
    00 00 00 00 00 00 00 00  00 00 00 00 00 00 00 00
    00 00 00 00 00 00 00 00
    08 00 00 00  a0 01 00 00                            ; registers at 416
    ; 372: MINIDUMP_MISC_INFO
    18 00 00 00  03 00 00 00                            ; 24 bytes, with pid and times
    74 24 00 00  f6 dd 89 6b  00 00 00 00  00 00 00 00  ; pid 9332
    ; 396: MINIDUMP_MEMORY_LIST
    01 00 00 00
    00 f0 0f 00 d0 00 00 00  10 00 00 00  b0 01 00 00   ; the stack
    ; 416: registers, registers, stack
    11 11 11 11 11 11 11 11
    22 22 22 22 22 22 22 22
    33 33 33 33 33 33 33 33 33 33 33 33 33 33 33 33
";

fn read(bytes: &[u8]) -> io::Result<DumpFacts> {
    read_dump(&mut Cursor::new(bytes))
}
fn changed(changes: &[(usize, u32)]) -> Vec<u8> {
    let mut dump = bytes(DUMP);
    for (offset, value) in changes {
        dump[*offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    dump
}
fn refusal(bytes: &[u8]) -> String {
    let error = read(bytes).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData, "{error}");
    error.to_string()
}

#[test]
fn a_small_dump_gives_its_facts() {
    let dump = bytes(DUMP);
    assert_eq!(dump.len(), 448);
    let facts = DumpFacts {
        bytes: 448,
        pid: Some(9332),
        thread_id: Some(9336),
        exception_code: Some(0xC000_0005),
        threads: vec![9336, 9340],
    };
    assert_eq!(read(&dump).unwrap(), facts);
    // From wherever the source stands.
    let mut source = Cursor::new(&dump);
    source.seek(SeekFrom::Start(100)).unwrap();
    assert_eq!(read_dump(&mut source).unwrap(), facts);
}

#[test]
fn a_dump_cut_at_any_byte_is_refused() {
    let dump = bytes(DUMP);
    for length in 0..dump.len() {
        assert_eq!(refusal(&dump[..length]), "the dump is cut", "{length}");
    }
}

#[test]
fn facts_that_a_dump_lacks_are_absent() {
    // Another stream type in the place of the exception, of the process, and of the threads and the memory.
    let hang = read(&changed(&[(44, 24)])).unwrap();
    assert_eq!((hang.thread_id, hang.exception_code), (None, None));
    assert_eq!(hang.pid, Some(9332));
    assert_eq!(read(&changed(&[(56, 24)])).unwrap().pid, None);
    // The process stream says that it holds no pid.
    assert_eq!(read(&changed(&[(376, 2)])).unwrap().pid, None);
    let bare = read(&changed(&[(32, 24), (68, 24)])).unwrap();
    assert_eq!(bare.threads, []);
    assert_eq!(bare.thread_id, Some(9336));
}

#[test]
fn broken_dumps_are_refused() {
    let huge = u32::MAX;
    for (what, changes, reason) in [
        (
            "signature",
            &[(0, 0)][..],
            "the file has no signature of a dump",
        ),
        ("version", &[(4, 0xA794)], "the dump has an unknown version"),
        (
            "no stream",
            &[(8, 0)],
            "the dump has an impossible number of streams",
        ),
        (
            "257 streams",
            &[(8, 257)],
            "the dump has an impossible number of streams",
        ),
        (
            "endless streams",
            &[(8, huge)],
            "the dump has an impossible number of streams",
        ),
        ("256 streams", &[(8, 256)], "the dump is cut"),
        ("directory at the end", &[(12, 448)], "the dump is cut"),
        ("directory far away", &[(12, huge)], "the dump is cut"),
        ("stream too long", &[(36, 345)], "the dump is cut"),
        ("stream endless", &[(36, huge)], "the dump is cut"),
        ("stream far away", &[(40, huge)], "the dump is cut"),
        ("unknown stream far away", &[(88, huge)], "the dump is cut"),
        (
            "streams that overflow together",
            &[(36, huge), (40, huge)],
            "the dump is cut",
        ),
        ("threads twice", &[(44, 3)], "the dump has a stream twice"),
        ("exception twice", &[(32, 6)], "the dump has a stream twice"),
        ("process twice", &[(80, 15)], "the dump has a stream twice"),
        (
            "thread list without its number",
            &[(36, 3)],
            "the dump has a stream that is too short",
        ),
        (
            "thread list without a place",
            &[(36, 0)],
            "the dump has a stream that is too short",
        ),
        (
            "a thread more than fits",
            &[(104, 3)],
            "the dump has a list that does not fit its stream",
        ),
        (
            "too many threads",
            &[(104, 65_537)],
            "the dump has a list that is too long",
        ),
        (
            "endless threads",
            &[(104, huge)],
            "the dump has a list that is too long",
        ),
        ("stack too long", &[(140, 17)], "the dump is cut"),
        ("stack far away", &[(144, huge)], "the dump is cut"),
        ("registers far away", &[(152, huge)], "the dump is cut"),
        (
            "registers of the last thread endless",
            &[(196, huge)],
            "the dump is cut",
        ),
        (
            "exception too short",
            &[(48, 167)],
            "the dump has a stream that is too short",
        ),
        (
            "registers of the exception far away",
            &[(368, huge)],
            "the dump is cut",
        ),
        (
            "process too short",
            &[(60, 23)],
            "the dump has a stream that is too short",
        ),
        (
            "memory list too long",
            &[(396, 2)],
            "the dump has a list that does not fit its stream",
        ),
        ("memory range too long", &[(408, 17)], "the dump is cut"),
        (
            "memory past the last address",
            &[(400, huge), (404, huge)],
            "the dump lists memory that cannot exist",
        ),
    ] {
        assert_eq!(refusal(&changed(changes)), reason, "{what}");
    }
}

#[test]
fn no_changed_number_makes_the_reader_panic() {
    // Every number of the dump in turn, with values at the edges. The result may be either; it must be one.
    for offset in (0..448).step_by(4) {
        for value in [0, 1, 3, 0x7FFF_FFFF, 0x8000_0000, u32::MAX - 1, u32::MAX] {
            let _ = read(&changed(&[(offset, value)]));
        }
    }
}

/// A file that says it is large and holds nothing: reading it would fail.
struct Large(u64);
impl Read for Large {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("read"))
    }
}
impl Seek for Large {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Ok(self.0)
    }
}

#[test]
fn a_file_larger_than_the_format_is_not_read() {
    let error = read_dump(&mut Large(DUMP_MAX_BYTES + 1)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert_eq!(error.to_string(), "the file is too large for a dump");
    // At the limit it is read, and an error of the file is passed on as it is.
    let error = read_dump(&mut Large(DUMP_MAX_BYTES)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
}
