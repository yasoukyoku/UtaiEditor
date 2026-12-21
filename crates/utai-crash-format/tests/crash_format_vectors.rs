// SPDX-License-Identifier: GPL-3.0-or-later
//! The layouts against fixed bytes, written by hand and checked with another program. A test that fails here means that
//! a process and the guardian of two builds no longer understand each other: change the code, not the bytes.
mod support;
use std::time::{Duration, UNIX_EPOCH};
use support::bytes;
use utai_crash_format::*;

/// 2026-12-21 06:01:58.730 UTC and 123.4 microseconds.
const REQUEST_TIME: u64 = 134_423_065_187_301_234;
/// 2026-12-21 06:01:57.005 UTC.
const START_TIME: u64 = 134_423_065_170_050_000;
const STEM: &str = "core-20261221T060158730Z-9332";

const CRASH_FRAME: &str = "
    05 00 00 00  28 00 00 00  ; kind 5, 40 bytes: the announcement
    01 00 00 00               ; version 1
    01 00 00 00               ; crashHandler
    74 24 00 00  2c 1a 00 00  ; pid 9332, thread 6700
    d0 7b 14 c9 10 91 dd 01   ; start time
    72 b7 1b ca 10 91 dd 01   ; request time
    05 00 00 c0               ; access violation
    00 00 00 00               ; no text
    00 00 00 00  14 00 00 00  ; kind 0, 20 bytes: the crash request
    a0 f0 56 34 12 00 00 00   ; address of the EXCEPTION_POINTERS
    74 24 00 00  2c 1a 00 00  05 00 00 c0
";
const PANIC_FRAME: &str = "
    05 00 00 00  2f 00 00 00  ; kind 5, 47 bytes: the announcement
    01 00 00 00               ; version 1
    02 00 00 00               ; panicHook
    74 24 00 00  2c 1a 00 00  ; pid 9332, thread 6700
    d0 7b 14 c9 10 91 dd 01   ; start time
    72 b7 1b ca 10 91 dd 01   ; request time
    20 00 55 20               ; the code of a panic
    07 00 00 00               ; 7 bytes of text
    62 6f 6f 6d 20 c3 a9      ; boom and an e with an acute accent
    00 00 00 00  14 00 00 00  ; kind 0, 20 bytes: the crash request
    a0 f0 56 34 12 00 00 00   ; address of the EXCEPTION_POINTERS
    74 24 00 00  2c 1a 00 00  20 00 55 20
";
const POINTERS: u64 = 0x12_3456_F0A0;

fn announcement(trigger: Trigger, exception_code: u32) -> Announcement {
    Announcement {
        trigger,
        pid: 9332,
        thread_id: 6700,
        process_start_time: START_TIME,
        request_time: REQUEST_TIME,
        exception_code,
    }
}

#[test]
fn frames_have_their_fixed_bytes() {
    let crash = announcement(Trigger::CrashHandler, 0xC000_0005);
    let frame = crash_frame(&crash, POINTERS);
    assert_eq!(frame.len(), 76);
    assert_eq!(frame.as_slice(), bytes(CRASH_FRAME));
    let panic = announcement(Trigger::PanicHook, PANIC_DUMP_CODE);
    assert_eq!(
        panic_frame(&panic, "boom \u{e9}", POINTERS),
        bytes(PANIC_FRAME)
    );
    // The two parts on their own.
    assert_eq!(
        announcement_message(&panic, "boom \u{e9}"),
        bytes(PANIC_FRAME)[..8 + 47]
    );
    assert_eq!(
        crash_request(POINTERS, 9332, 6700, 0xC000_0005).as_slice(),
        &bytes(CRASH_FRAME)[48..]
    );
}

#[test]
fn announcements_are_read_back() {
    // The server takes the header away.
    assert_eq!(
        Announcement::decode(&bytes(CRASH_FRAME)[8..48]),
        Ok((
            announcement(Trigger::CrashHandler, 0xC000_0005),
            String::new()
        ))
    );
    assert_eq!(
        Announcement::decode(&bytes(PANIC_FRAME)[8..55]),
        Ok((
            announcement(Trigger::PanicHook, PANIC_DUMP_CODE),
            "boom \u{e9}".into()
        ))
    );
    // Fields that a later build adds after the text.
    assert_eq!(
        Announcement::decode(&bytes(PANIC_FRAME)[8..]).unwrap().1,
        "boom \u{e9}"
    );
}

#[test]
fn announcements_that_say_nothing_useful_are_refused() {
    let whole = bytes(PANIC_FRAME)[8..55].to_vec();
    for length in 0..whole.len() {
        assert_eq!(
            Announcement::decode(&whole[..length]),
            Err(AnnouncementError::Truncated),
            "{length}"
        );
    }
    let changed = |offset: usize, value: u32| {
        let mut bytes = whole.clone();
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        Announcement::decode(&bytes)
    };
    assert_eq!(changed(0, 2), Err(AnnouncementError::Version(2)));
    assert_eq!(changed(4, 0), Err(AnnouncementError::Trigger(0)));
    assert_eq!(changed(4, 3), Err(AnnouncementError::Trigger(3)));
    assert_eq!(changed(36, 4096), Err(AnnouncementError::Truncated));
    assert_eq!(changed(36, 4097), Err(AnnouncementError::TextTooLong(4097)));
    assert_eq!(
        changed(36, u32::MAX),
        Err(AnnouncementError::TextTooLong(u32::MAX))
    );
    // A text that is cut inside a character still brings its dump.
    assert_eq!(changed(36, 6).unwrap().1, "boom \u{fffd}");
}

#[test]
fn long_panic_texts_are_cut_between_characters() {
    let panic = announcement(Trigger::PanicHook, PANIC_DUMP_CODE);
    // 4095 bytes and a character of two bytes.
    let text = "a".repeat(4095) + "\u{e9}and more";
    let frame = panic_frame(&panic, &text, POINTERS);
    assert_eq!(frame.len(), 8 + 40 + 4095 + 28);
    assert_eq!(frame[4..8], 4135_u32.to_le_bytes());
    let (_, read) = Announcement::decode(&frame[8..8 + 40 + 4095]).unwrap();
    assert_eq!(read, "a".repeat(4095));
    let full = panic_frame(&panic, &"a".repeat(5000), POINTERS);
    assert_eq!(full.len(), 8 + 40 + 4096 + 28);
}

#[test]
fn only_the_servers_acknowledgement_is_one() {
    assert!(is_acknowledgement(&[1, 0, 0, 0, 0, 0, 0, 0]));
    // A pong, a request, an acknowledgement with a size, and nothing.
    for answer in [
        [3, 0, 0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 20, 0, 0, 0],
        [1, 0, 0, 0, 1, 0, 0, 0],
        [0; 8],
    ] {
        assert!(!is_acknowledgement(&answer), "{answer:?}");
    }
}

#[test]
fn file_names_have_their_fixed_text() {
    assert_eq!(stem("core", REQUEST_TIME, 9332), STEM);
    for (filetime, text) in [
        (0, "16010101T000000000Z"),
        (116_444_736_000_000_000, "19700101T000000000Z"),
        (125_963_423_999_990_000, "20000229T235959999Z"),
        (133_536_816_000_010_000, "20240229T120000001Z"),
        (134_432_351_999_990_000, "20261231T235959999Z"),
        (134_432_352_000_000_000, "20270101T000000000Z"),
        (157_520_159_999_990_000, "21000228T235959999Z"),
        (157_520_160_000_000_000, "21000301T000000000Z"),
        (2_650_467_743_999_990_000, "99991231T235959999Z"),
        (u64::MAX, "99991231T235959999Z"),
    ] {
        let name = format!("audio-{text}-1");
        assert_eq!(stem("audio", filetime, 1), name);
        let parsed = parse_stem(&name).unwrap();
        assert_eq!(parsed.filetime, filetime.min(2_650_467_743_999_990_000));
    }
}

#[test]
fn file_names_are_parsed_from_the_right() {
    assert_eq!(
        parse_stem(STEM),
        Some(DumpName {
            instance: "core".into(),
            filetime: 134_423_065_187_300_000,
            pid: 9332
        })
    );
    // An instance may look like a file name itself.
    let nested = format!("a-{}-7", &STEM[5..24]);
    let name = stem(&nested, REQUEST_TIME, u32::MAX);
    assert_eq!(parse_stem(&name).unwrap().instance, nested);
    assert_eq!(parse_stem(&name).unwrap().pid, u32::MAX);
}

#[test]
fn names_of_other_files_are_not_ours() {
    for text in [
        "",
        "core",
        "core-9332",
        "20261221T060158730Z-9332",
        "-20261221T060158730Z-9332",
        "co re-20261221T060158730Z-9332",
        "a.b-20261221T060158730Z-9332",
        "123456789012345678901234567890123-20261221T060158730Z-9332",
        "core-20261221T060158730Z-",
        "core-20261221T060158730Z-+932",
        "core-20261221T060158730Z-09332",
        "core-20261221T060158730Z-4294967296",
        "core-20261221T060158730Z-9332.dmp",
        "core-20261221T060158730Z-9332 ",
        "core-20261221T060158730-9332",
        "core-20261221t060158730Z-9332",
        "core-20261221T060158730z-9332",
        "core-20261221 060158730Z-9332",
        "core-+0261221T060158730Z-9332",
        "core-20261321T060158730Z-9332",
        "core-20260021T060158730Z-9332",
        "core-20260231T060158730Z-9332",
        "core-20260229T060158730Z-9332",
        "core-20261200T060158730Z-9332",
        "core-20261221T240158730Z-9332",
        "core-20261221T066058730Z-9332",
        "core-20261221T060160730Z-9332",
        "core-16001231T235959999Z-9332",
        // The day before the first one that a FILETIME can name.
        "core-16010100T000000000Z-9332",
        "core-2026122\u{e9}T06015873Z-9332",
    ] {
        assert_eq!(parse_stem(text), None, "{text}");
    }
}

#[test]
fn any_instance_gives_one_safe_file_name() {
    for (instance, safe) in [
        ("voice_1-b", "voice_1-b"),
        ("", "unknown"),
        (r"..\..\x", "______x"),
        ("a:b/c.d e\0", "a_b_c_d_e_"),
        ("\u{e9}\u{1f600}", "__"),
        (
            "1234567890123456789012345678901234567890",
            "12345678901234567890123456789012",
        ),
    ] {
        let name = stem(instance, REQUEST_TIME, 9332);
        assert_eq!(name, format!("{safe}-20261221T060158730Z-9332"));
        assert_eq!(parse_stem(&name).unwrap().instance, safe);
    }
}

#[test]
fn system_times_become_filetimes() {
    assert_eq!(filetime(UNIX_EPOCH), 116_444_736_000_000_000);
    // Python gives 1797832918.730123 seconds since 1970 for the time of the vectors.
    let time = UNIX_EPOCH + Duration::new(1_797_832_918, 730_123_400);
    assert_eq!(filetime(time), REQUEST_TIME);
    assert_eq!(
        filetime(UNIX_EPOCH - Duration::from_secs(1)),
        116_444_735_990_000_000
    );
}

#[test]
fn triggers_and_reasons_have_the_contracts_names() {
    let schema = include_str!("../../../protocol/schema/protocol.json");
    let values = |name: &str| -> Vec<&str> {
        let (_, definition) = schema.split_once(&format!("\"{name}\": {{")).unwrap();
        let (_, list) = definition.split_once('[').unwrap();
        let (list, _) = list.split_once(']').unwrap();
        list.split('"').skip(1).step_by(2).collect()
    };
    for (trigger, code, name) in [
        (Trigger::CrashHandler, 1, "crashHandler"),
        (Trigger::PanicHook, 2, "panicHook"),
    ] {
        assert_eq!(trigger.code(), code);
        assert_eq!(Trigger::from_code(code), Some(trigger));
        assert_eq!(trigger.name(), name);
        assert!(values("DumpTrigger").contains(&name));
    }
    assert_eq!(Trigger::from_code(0), None);
    assert_eq!(Trigger::from_code(3), None);
    let reasons = DumpAbsence::ALL.map(DumpAbsence::name);
    assert_eq!(
        reasons,
        [
            "noChannel",
            "notRequested",
            "refused",
            "interrupted",
            "writeFailed",
            "notStarted"
        ]
    );
    assert_eq!(values("DumpAbsence"), reasons);
}

#[test]
fn limits_have_their_values() {
    assert_eq!(PANIC_DUMP_CODE, 0x2055_0020);
    assert_eq!(PANIC_DUMPS_MAX, 4);
    assert_eq!(SOCKET_PATH_MAX_BYTES, 107);
    assert_eq!(ANNOUNCEMENT_FRAME_KIND, 5);
    assert_eq!(ANNOUNCEMENT_MESSAGE_KIND, 1);
}
