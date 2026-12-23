// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::journal::{
    format::{Content, GROUP_BYTES, Header, LINE_BYTES, Rest, Unusable, begin, read},
    mark::LAST,
};
use std::{
    collections::BTreeSet,
    io::{self, Cursor, Read, Seek, SeekFrom},
};
use utai_doc::OPERATIONS;
use utai_protocol::types::DocSetAsideReason;

/// The journal of a release stays readable for ever, so this file is never changed. A build with a newer format gets a
/// sample of its own beside it. It was not written by the code that is tested here.
const SAMPLE: &str = include_str!("format-1.utai-journal");
const DOCUMENT: &str = "5f0c1a52-7d3e-4b6f-9a81-2c4e6f8a0b1d";

fn line(json: &str) -> String {
    format!("{:08x} {json}\n", crc32fast::hash(json.as_bytes()))
}
fn read_text(text: impl AsRef<[u8]>) -> Result<Content, Unusable> {
    read_journal(Cursor::new(text.as_ref()))
}
fn corrupt(text: impl AsRef<[u8]>) -> String {
    match read_text(text) {
        Err(Unusable::Corrupt(why)) => why,
        other => panic!("{other:?}"),
    }
}
/// A header line with these fields beside or instead of the usual ones.
fn header(fields: Value) -> String {
    let mut header = json!({"utaiJournal":1,"document":DOCUMENT,"revision":0,"base":0});
    for (name, value) in fields.as_object().unwrap() {
        header[name] = value.clone();
    }
    line(&header.to_string())
}

/// A small journal with the ends of its lines, and the document after the base and after each record behind it.
struct Small {
    bytes: Vec<u8>,
    ends: Vec<usize>,
    documents: Vec<Document>,
}
fn small() -> Small {
    let mut editor = Editor::default();
    editor.group(&[set_format(), add_track()]);
    let mut bytes = begin(&mut Header::new(DOCUMENT.into()), &editor.0);
    let mut documents = vec![editor.0.clone()];
    for commands in [
        &[gain(-1.5)][..],
        &[
            gain(-2.5),
            add_clip("00000000-0000-4000-8000-000000000002", 1),
        ],
        &[gain(-3.5)],
    ] {
        let group = editor.group(commands);
        bytes.extend(group.line(Some(editor.0.revision())));
        documents.push(editor.0.clone());
    }
    let ends = (1..=bytes.len())
        .filter(|end| bytes[end - 1] == b'\n')
        .collect();
    Small {
        bytes,
        ends,
        documents,
    }
}

#[test]
fn the_sample_of_format_1_has_every_command_and_gives_the_same_document() {
    let content = read_text(SAMPLE).unwrap();
    assert_eq!(content.rest, Rest::Nothing);
    assert_eq!(content.end, SAMPLE.len() as u64);
    assert_eq!(
        serde_json::to_value(&content.document).unwrap(),
        json!({
            "revision": 1210,
            "sampleRateHz": 48000,
            "tempoMap": [{"tick": 0, "bpm": 120.0}],
            "meterMap": [{"bar": 0, "num": 4, "den": 4}],
            "tracks": [
                {"trackId": TRACK, "name": "Caf\u{e9} \"1\"", "kind": "audio", "gainDb": 3.2798866426639313e-9,
                 "pan": -0.25, "mute": false, "clips": [
                    {"clipId": "00000000-0000-4000-8000-000000000012",
                     "sourcePath": r"\\?\UNC\server\share\take 2.wav", "sourceStartFrame": 0,
                     "lengthFrames": 9_007_199_254_716_991_u64, "timelineStartTick": 480, "gainDb": 0.0,
                     "fadeInFrames": 0, "fadeOutFrames": 0}]},
                {"trackId": "00000000-0000-4000-8000-000000000002", "name": "\u{1f3b5} 2", "kind": "audio",
                 "gainDb": 0.0, "pan": 0.0, "mute": false, "clips": []},
            ],
        }),
        "a build reads every format that was released. If the document only got a new field, add its default here"
    );
    assert_eq!(content.header.document, DOCUMENT);
    assert!(content.header.test);
    let aside = content.header.set_aside.clone().unwrap();
    let journal = r"\\server\share\recovery\document.utai-journal";
    assert_eq!((&*aside.path, aside.run.len()), (journal, 32));
    assert_eq!(aside.kept_as, format!("{journal}.kept-1"));
    assert_eq!(
        aside.detail,
        "Line 9 of the journal: the checksum is wrong."
    );

    // The commands of each record, the base first.
    let records: Vec<Vec<DocCommand>> = SAMPLE
        .lines()
        .skip(1)
        .map(|line| {
            let record: Value = serde_json::from_str(&line[9..]).unwrap();
            let entries = record["commands"].as_array().unwrap();
            let commands = entries.iter().map(|entry| entry["command"].clone());
            commands
                .map(|c| serde_json::from_value(c).unwrap())
                .collect()
        })
        .collect();
    let has: BTreeSet<_> = records.iter().flatten().map(|c| c.op.as_str()).collect();
    assert_eq!(
        has,
        BTreeSet::from(OPERATIONS),
        "an older build cannot read a journal with a new command, so the format rises and gets a new sample"
    );

    // What is written today is the same to the byte. A command with a new field is not, and that raises the format too.
    let base = SAMPLE.split_inclusive('\n').take(2).collect::<String>();
    let mut editor = Editor(read_text(base).unwrap().document);
    let mut written = begin(&mut content.header.clone(), &editor.0);
    for commands in &records[1..] {
        let group = editor.group(commands);
        written.extend(group.line(Some(editor.0.revision())));
    }
    assert_eq!(
        String::from_utf8(written).unwrap(),
        SAMPLE,
        "if a command has a new field, the format rises and gets a new sample"
    );
}

#[test]
fn a_cut_behind_the_base_is_an_unfinished_append_and_one_before_that_is_not() {
    let journal = small();
    let base_end = journal.ends[1];
    for end in 0..=journal.bytes.len() {
        let read = read_text(&journal.bytes[..end]);
        if end < base_end {
            assert!(matches!(read, Err(Unusable::Corrupt(_))), "{end}: {read:?}");
            continue;
        }
        let content = read.unwrap();
        let whole = journal.ends[1..].iter().filter(|e| **e <= end).count() - 1;
        assert_eq!(content.document, journal.documents[whole], "{end}");
        assert_eq!(content.end, journal.ends[whole + 1] as u64);
        assert_eq!(content.base_end, base_end as u64);
        let rest = if journal.ends.contains(&end) {
            Rest::Nothing
        } else {
            Rest::Torn
        };
        assert_eq!(content.rest, rest, "{end}");
    }
}

/// The places that an opening comes to, and what it gives if the record at this place is left out.
fn left_out(bytes: &[u8], place: Option<u64>) -> (Vec<u64>, Result<Content, Unusable>) {
    let mut places = vec![];
    let content = read(Cursor::new(bytes), place, |place| places.push(place));
    (places, content)
}

#[test]
fn an_opening_tells_each_place_and_leaves_out_what_begins_there() {
    let Small {
        bytes,
        ends,
        documents,
    } = small();
    let base = documents[0].clone();
    // The base is one record. Behind the third one after it the reader looks for a fourth.
    let (places, whole) = left_out(&bytes, None);
    assert_eq!(places, [0, 1, 2, 3, 4, LAST]);
    assert_eq!(whole.unwrap().rest, Rest::Nothing);
    for (place, good) in [(1, 0), (2, 1), (3, 2), (LAST, 2)] {
        let content = left_out(&bytes, Some(place)).1.unwrap();
        assert_eq!(content.document, documents[good]);
        assert_eq!(content.end, ends[good + 1] as u64);
        let why = "it is left out with all that follows, as the user chose".into();
        let line = good as u64 + 3;
        assert_eq!(content.rest, Rest::Damage { line, why });
    }
    // The file can have less than at the opening that ended core, or damage before that place.
    let content = left_out(&bytes[..ends[2]], Some(3)).1.unwrap();
    assert_eq!(
        (content.document, content.rest),
        (documents[1].clone(), Rest::Nothing)
    );
    let mut damaged = bytes.clone();
    damaged[ends[1] + 20] ^= 1;
    let content = left_out(&damaged, Some(3)).1.unwrap();
    assert_eq!(content.document, base);
    let why = "the checksum is wrong".into();
    assert_eq!(content.rest, Rest::Damage { line: 3, why });

    // Of a base nothing can be left out.
    for place in [0, LAST] {
        let (places, content) = left_out(&bytes[..ends[1]], Some(place));
        let content = content.unwrap();
        assert_eq!(
            (content.document, content.rest),
            (base.clone(), Rest::Nothing)
        );
        assert_eq!(places, [0, 1, 0]);
    }
    let (places, content) = left_out(&bytes[..ends[1] - 1], None);
    assert!(matches!(content, Err(Unusable::Corrupt(_))));
    assert_eq!(places, [0]);
}

#[test]
fn no_flipped_bit_passes_silently_but_in_the_last_line_end() {
    let Small {
        mut bytes,
        ends,
        documents,
    } = small();
    let last = bytes.len() - 1;
    for place in 0..=last {
        // The line that has this byte.
        let line = ends.iter().filter(|end| **end <= place).count();
        for bit in 0..8 {
            bytes[place] ^= 1 << bit;
            let read = read_text(&bytes);
            bytes[place] ^= 1 << bit;
            if line < 2 {
                assert!(
                    matches!(read, Err(Unusable::Corrupt(_))),
                    "{place}: {read:?}"
                );
                continue;
            }
            let content = read.unwrap();
            assert_eq!(content.document, documents[line - 2], "{place}");
            assert_eq!(content.end, ends[line - 1] as u64);
            match content.rest {
                Rest::Torn => assert_eq!(place, last),
                Rest::Damage { line: told, .. } => assert_eq!(told, line as u64 + 1),
                Rest::Nothing => panic!("bit {bit} of byte {place} passed"),
            }
        }
    }
}

/// Counts the bytes that are read.
struct Counted(Cursor<Vec<u8>>, usize);
impl Read for Counted {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.0.read(buffer)?;
        self.1 += read;
        Ok(read)
    }
}
impl Seek for Counted {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

#[test]
fn a_line_that_is_too_long_is_damage_and_is_not_read_to_its_end() {
    let journal = small();
    for end in ["", "\n"] {
        let long = "x".repeat(5 << 20) + end;
        for start in [&journal.bytes[..], b""] {
            let mut input = Counted(Cursor::new([start, long.as_bytes()].concat()), 0);
            match read_journal(&mut input) {
                Ok(content) => {
                    assert_eq!(&content.document, journal.documents.last().unwrap());
                    assert!(matches!(content.rest, Rest::Damage { line: 6, .. }));
                }
                Err(Unusable::Corrupt(_)) => assert!(start.is_empty()),
                Err(other) => panic!("{other:?}"),
            }
            // One buffer more, which is also read ahead of the last good line.
            assert!(
                input.1 <= start.len() + LINE_BYTES + (1 << 16),
                "{}",
                input.1
            );
        }
    }
    // An unfinished append just below the limit is one.
    let mut bytes = journal.bytes.clone();
    bytes.resize(bytes.len() + LINE_BYTES - 1, b'x');
    assert_eq!(read_text(bytes).unwrap().rest, Rest::Torn);
}

#[test]
fn a_record_that_does_not_fit_is_damage_and_leaves_nothing_of_itself() {
    let Small {
        bytes, documents, ..
    } = small();
    let good = r#"{"command":{"op":"track.set","targetId":"00000000-0000-4000-8000-000000000001","fields":{"pan":1}}}"#;
    let record = |revision: u64, entries: &str| {
        line(&format!(
            r#"{{"revision":{revision},"commands":[{entries}]}}"#
        ))
    };
    let revision = documents.last().unwrap().revision();
    // The start is good, or the rest would prove nothing.
    let next = record(revision + 1, good);
    let content = read_text([&bytes, next.as_bytes()].concat()).unwrap();
    assert_eq!(content.rest, Rest::Nothing);
    assert_eq!(content.document.tracks()[0].pan, 1.0);
    let content = read_text([&bytes, next.as_bytes(), b"\n"].concat()).unwrap();
    assert!(matches!(content.rest, Rest::Damage { line: 7, .. }));

    let follow = "the revision does not follow the one before";
    let contract = "a command is not one of the contract";
    let no_record = "the line is no record";
    let of = |entry: &str| record(revision + 1, entry);
    let half = format!(
        "{good},{}",
        good.replace(r#""pan":1"#, r#""name":"Half","pan":2"#)
    );
    for (text, expected) in [
        (record(revision, good), follow),
        (record(revision + 2, good), follow),
        (record(revision + 1, &format!("{good},{good}")), follow),
        (record(u64::MAX, good), follow),
        (line(&format!(r#"{{"commands":[{good}]}}"#)), follow),
        (of(&good.replace("\"op\"", "\"does\"")), contract),
        (
            of(&good.replace("\"fields\"", "\"sure\":false,\"fields\"")),
            contract,
        ),
        (of(&good.replace(":1}", ":9007199254740992}")), contract),
        (
            of(&good.replace("track.set", "track.turn")),
            "a command fails with DOC_COMMAND_INVALID",
        ),
        (
            of(&good.replace("0001", "0009")),
            "a command fails with DOC_TARGET_NOT_FOUND",
        ),
        // The first command and the name in the second one are good.
        (
            record(revision + 2, &half),
            "a command fails with DOC_COMMAND_INVALID",
        ),
        (of("7"), no_record),
        (line("[]"), no_record),
        (line(""), no_record),
        ("00000000\n".into(), "the line is too short"),
        (next.to_uppercase(), "the checksum is wrong"),
    ] {
        // Good records behind the damage do not count either.
        for tail in ["", &next] {
            let content = read_text([&bytes, text.as_bytes(), tail.as_bytes()].concat()).unwrap();
            assert_eq!(&content.document, documents.last().unwrap(), "{text}");
            assert_eq!(content.end, bytes.len() as u64);
            let why = expected.to_owned();
            assert_eq!(content.rest, Rest::Damage { line: 6, why }, "{text}");
        }
    }

    // A field that nobody has to know stands beside the command.
    let undo = good.replacen('{', r#"{"undo":7,"#, 1);
    let more = record(revision + 1, &undo).replace("\"commands\"", "\"by\":1,\"commands\"");
    let content = read_text([&bytes, line(&more[9..more.len() - 1]).as_bytes()].concat()).unwrap();
    assert_eq!(content.rest, Rest::Nothing);
}

#[test]
fn a_header_or_base_that_does_not_fit_gives_no_document() {
    let base = line(&format!(
        r#"{{"commands":[{},{}]}}"#,
        entry(&set_format()),
        entry(&add_track())
    ));
    let good = header(json!({"revision":7,"base":1})) + &base;
    let content = read_text(&good).unwrap();
    assert_eq!(content.document.revision(), 7);
    assert_eq!(content.document.tracks().len(), 1);
    let content = read_text(header(json!({"later":[1]}))).unwrap();
    assert_eq!(content.document, Document::default());
    // A reason of a later version counts as damage.
    for (reason, known) in [
        (json!("later"), DocSetAsideReason::Damaged),
        (json!(7), DocSetAsideReason::Damaged),
        (json!("altered"), DocSetAsideReason::Altered),
    ] {
        let aside = json!({"run":"1","path":"a","keptAs":"b","reason":reason,"detail":"c"});
        let content = read_text(header(json!({"setAside":aside}))).unwrap();
        assert_eq!(content.header.set_aside.unwrap().reason, known);
    }

    for text in [
        String::new(),
        "\n".into(),
        line("7"),
        line("{}"),
        header(json!({"utaiJournal":0})),
        header(json!({"utaiJournal":-1})),
        header(json!({"document":"other"})),
        header(json!({"revision":9_007_199_254_740_992_u64})),
        header(json!({"base":null})),
        header(json!({"base":2})) + &base,
        header(json!({"base":u64::MAX})) + &base,
        header(json!({"base":1})) + &base.replace("track.add", "track.new"),
        header(json!({"base":1})) + &line(r#"{"revision":1,"commands":[]}"#),
        // A track that is not there.
        header(json!({"base":1})) + &line(&format!(r#"{{"commands":[{}]}}"#, entry(&gain(0.0)))),
    ] {
        println!("{text}{}", corrupt(&text));
    }
    let newer = header(json!({"utaiJournal":2,"document":7,"base":"other"})) + "anything";
    assert!(matches!(read_text(newer), Err(Unusable::Newer(2))));
}

#[test]
fn a_group_ends_at_its_limit_and_a_longer_command_has_one_of_its_own() {
    let id = |n| format!("00000000-0000-4000-8000-0000000001{n:02}");
    let mut editor = Editor::default();
    editor.group(&[set_format(), add_track()]);
    let entry_of = |bytes| entry(&add_clip(&id(0), bytes));
    let (long, longer) = (entry_of(GROUP_BYTES / 3), entry_of(GROUP_BYTES + 1));
    let mut group = Group::default();
    let taken = (0..5).take_while(|_| group.add(&long)).count();
    assert_eq!((taken, group.commands()), (2, 2));
    assert!(!group.add(&longer));
    assert!(
        group.add(&entry(&gain(0.0))),
        "there is room for a short one"
    );
    let mut group = Group::default();
    assert!(group.add(&longer));
    assert!(!group.add(&entry(&gain(0.0))));

    // The base has as many records as it needs.
    for (n, bytes) in [1, GROUP_BYTES + 1, 2, GROUP_BYTES / 2, GROUP_BYTES / 2]
        .into_iter()
        .enumerate()
    {
        editor.group(&[add_clip(&id(n), bytes)]);
    }
    let journal = begin(&mut Header::new(DOCUMENT.into()), &editor.0);
    // The header; what comes before the long clip, that clip, the third and fourth one, the fifth one.
    let lines = journal.split_inclusive(|byte| *byte == b'\n');
    assert_eq!(lines.count(), 1 + 4);
    let content = read_text(&journal).unwrap();
    assert_eq!(content.document, editor.0);
    assert_eq!(content.base_end, journal.len() as u64);
}
