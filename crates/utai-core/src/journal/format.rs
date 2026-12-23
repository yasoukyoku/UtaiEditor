// SPDX-License-Identifier: GPL-3.0-or-later
//! The bytes of the journal: a header, the commands that make the document as it was when the journal was started (the
//! base), and one record for each group after that, each a line of JSON with a checksum. What is read is untrusted, and
//! no number in it is used to allocate anything.
use super::mark::LAST;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, value::RawValue};
use std::io::{self, BufRead, BufReader, Read, Seek};
use utai_doc::{Document, MAX_SAFE_INTEGER, Replay, valid_uuid};
use utai_protocol::{
    constants::MAX_MESSAGE_BYTES,
    runtime,
    types::{DocCommand, DocSetAsideReason},
};

/// Rises when an older build would misread the file, so with each new command and each new field of a command too.
pub(crate) const FORMAT: u32 = 1;
/// A group takes no command that would make it longer.
pub(crate) const GROUP_BYTES: usize = 1 << 20;
/// The reader takes no line that is longer.
pub(crate) const LINE_BYTES: usize = 4 << 20;
// A command that is recorded came in one message and has little more than that one, so the reader takes its line.
const _: () = assert!(LINE_BYTES as u64 >= 2 * MAX_MESSAGE_BYTES);

/// The first line. Every later format keeps it readable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Header {
    utai_journal: u32,
    /// The id of the document.
    pub document: String,
    /// The revision of the document after the base.
    revision: u64,
    /// How many records form the base.
    base: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set_aside: Option<SetAside>,
    /// The document was made by `doc.newTestProject`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test: bool,
}

/// An older file that was kept under another name. It stands in the header, so that a later core of the same run can tell
/// it too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SetAside {
    pub run: String,
    pub path: String,
    pub kept_as: String,
    /// The header names it only if it is not damage. One that this build does not know, from a later version, must not
    /// make the journal unreadable.
    #[serde(
        default = "damaged",
        deserialize_with = "reason",
        skip_serializing_if = "is_damaged"
    )]
    pub reason: DocSetAsideReason,
    pub detail: String,
}
fn damaged() -> DocSetAsideReason {
    DocSetAsideReason::Damaged
}
fn is_damaged(reason: &DocSetAsideReason) -> bool {
    *reason == DocSetAsideReason::Damaged
}
fn reason<'de, D: Deserializer<'de>>(from: D) -> Result<DocSetAsideReason, D::Error> {
    let value = Value::deserialize(from)?;
    Ok(serde_json::from_value(value).unwrap_or(DocSetAsideReason::Damaged))
}

impl Header {
    pub fn new(document: String) -> Self {
        Self {
            utai_journal: FORMAT,
            document,
            revision: 0,
            base: 0,
            set_aside: None,
            test: false,
        }
    }
}

/// The commands of one record.
#[derive(Default)]
pub(crate) struct Group {
    entries: String,
    commands: u64,
}

impl Group {
    /// Takes the text of a command from [`entry`], or says that it belongs into the next group. A command that is longer
    /// than a group may be has one of its own.
    pub fn add(&mut self, entry: &str) -> bool {
        if self.commands > 0 {
            if self.entries.len() + 1 + entry.len() > GROUP_BYTES {
                return false;
            }
            self.entries.push(',');
        }
        self.entries.push_str(entry);
        self.commands += 1;
        true
    }
    pub fn commands(&self) -> u64 {
        self.commands
    }
    /// The line of the group, with the revision after its last command. A record of the base has none.
    pub fn line(&self, revision: Option<u64>) -> Vec<u8> {
        let revision = revision.map(|revision| format!(r#""revision":{revision},"#));
        let revision = revision.unwrap_or_default();
        line(&format!(r#"{{{revision}"commands":[{}]}}"#, self.entries))
    }
}

/// A command as it stands in a record. An entry is an object, so that it can get fields beside the command.
pub(crate) fn entry(command: &DocCommand) -> String {
    let command = serde_json::to_string(command).expect("a command has a text");
    format!(r#"{{"command":{command}}}"#)
}

/// A whole new journal that begins with this document. The header gets its revision and the number of records.
pub(crate) fn begin(header: &mut Header, document: &Document) -> Vec<u8> {
    let mut groups: Vec<Group> = vec![];
    for command in document.commands() {
        let entry = entry(&command);
        if !groups.last_mut().is_some_and(|group| group.add(&entry)) {
            let mut group = Group::default();
            group.add(&entry);
            groups.push(group);
        }
    }
    header.utai_journal = FORMAT;
    header.revision = document.revision();
    header.base = groups.len() as u64;
    let mut bytes = first_line(header);
    for group in groups {
        bytes.append(&mut group.line(None));
    }
    bytes
}
pub(crate) fn first_line(header: &Header) -> Vec<u8> {
    line(&serde_json::to_string(header).expect("a header has a text"))
}

/// The checksum is CRC-32 as in zip files (IEEE).
fn line(json: &str) -> Vec<u8> {
    format!("{:08x} {json}\n", crc32fast::hash(json.as_bytes())).into_bytes()
}

/// The JSON text of a line.
fn text(line: &[u8]) -> Result<&[u8], &'static str> {
    let line = line.strip_suffix(b"\n").ok_or("the line has no end")?;
    let (sum, json) = line.split_at_checked(9).ok_or("the line is too short")?;
    // Compared as text: a number would also be read from capital letters, and a flipped bit makes those.
    if sum != format!("{:08x} ", crc32fast::hash(json)).as_bytes() {
        return Err("the checksum is wrong");
    }
    Ok(json)
}

/// Why a journal gives no document.
#[derive(Debug)]
pub(crate) enum Unusable {
    Read(io::Error),
    /// The number of a format that only a newer version knows.
    Newer(u32),
    /// The header or the base. What a part of a base makes is a document that never existed.
    Corrupt(String),
}
impl From<io::Error> for Unusable {
    fn from(error: io::Error) -> Self {
        Self::Read(error)
    }
}

/// What a journal holds.
#[derive(Debug)]
pub(crate) struct Content {
    pub header: Header,
    pub document: Document,
    /// Where the header ends, the base, and the last record that is in the document.
    pub header_end: u64,
    pub base_end: u64,
    pub end: u64,
    pub rest: Rest,
}

/// What stands behind the last record that is in the document.
#[derive(Debug, PartialEq)]
pub(crate) enum Rest {
    Nothing,
    /// No line end: an append that never finished, so nobody was told that it is recorded.
    Torn,
    /// From this line of the file on, the header being the first one.
    Damage {
        line: u64,
        why: String,
    },
}

/// Reads a journal from its beginning and replays it. Tells each place that it comes to ([`super::mark`]) before it reads
/// on there. The record at the place `leave_out` counts as damage; that is the last one if it is [`LAST`].
pub(crate) fn read(
    mut input: impl Read + Seek,
    mut leave_out: Option<u64>,
    mut at: impl FnMut(u64),
) -> Result<Content, Unusable> {
    // How many records to replay, and why not the one behind them.
    let mut stop: Option<(u64, String)> = None;
    'again: loop {
        input.rewind()?;
        at(0);
        let mut reader = Reader::new(&mut input)?;
        let mut replay = Replay::default();
        let header_end = reader.end;
        let mut base_end = header_end;
        let rest = loop {
            let line = reader.records + 2;
            let damage = |why| Rest::Damage { line, why };
            if let Some((records, why)) = &stop
                && *records == reader.records
            {
                break damage(why.clone());
            }
            let place = reader.place();
            if place > 0 {
                if leave_out == Some(place) {
                    break damage("it is left out with all that follows, as the user chose".into());
                }
                at(place);
            }
            let in_base = reader.in_base();
            let why = match reader.next()? {
                Next::Record(commands) => {
                    match commands
                        .iter()
                        .try_for_each(|command| replay.apply(command))
                    {
                        Ok(()) => {
                            if in_base {
                                base_end = reader.end;
                            }
                            continue;
                        }
                        Err(error) => {
                            let why = format!("a command fails with {}", error.code);
                            if !in_base {
                                // The document has a part of the record.
                                stop = Some((reader.records - 1, why));
                                continue 'again;
                            }
                            why
                        }
                    }
                }
                Next::End if !in_base => break Rest::Nothing,
                Next::Torn if !in_base => break Rest::Torn,
                Next::End | Next::Torn => "the file ends inside the base".into(),
                Next::Damage(why) if !in_base => break damage(why.into()),
                Next::Damage(why) => why.into(),
            };
            return Err(Unusable::Corrupt(why));
        };
        let behind = reader.place() - 1;
        if leave_out == Some(LAST) && behind > 0 {
            leave_out = Some(behind);
            continue;
        }
        at(if behind > 0 { LAST } else { 0 });
        return Ok(Content {
            document: replay.finish(reader.revision),
            header_end,
            base_end,
            end: reader.end,
            rest,
            header: reader.header,
        });
    }
}

enum Next {
    Record(Vec<DocCommand>),
    Torn,
    Damage(&'static str),
    End,
}

/// Reads line after line and checks each one, but does not replay.
struct Reader<R> {
    input: BufReader<R>,
    line: Vec<u8>,
    header: Header,
    /// How many records were good, where the last one ends and the revision after it.
    records: u64,
    end: u64,
    revision: u64,
}

impl<R: Read> Reader<R> {
    fn new(input: R) -> Result<Self, Unusable> {
        let mut input = BufReader::with_capacity(1 << 16, input);
        let mut line = Vec::new();
        next_line(&mut input, &mut line)?;
        let header = header(&line)?;
        Ok(Self {
            end: line.len() as u64,
            revision: header.revision,
            records: 0,
            input,
            line,
            header,
        })
    }
    fn in_base(&self) -> bool {
        self.records < self.header.base
    }
    /// The number of the next record, counted from the end of the base; 0 if that one is in the base.
    fn place(&self) -> u64 {
        (self.records + 1).saturating_sub(self.header.base)
    }
    fn next(&mut self) -> io::Result<Next> {
        next_line(&mut self.input, &mut self.line)?;
        if self.line.is_empty() {
            return Ok(Next::End);
        }
        // No line that was written is as long as the limit, so one without an end that is as long is no torn append.
        if !self.line.ends_with(b"\n") && self.line.len() < LINE_BYTES {
            return Ok(Next::Torn);
        }
        Ok(match self.record() {
            Ok((revision, commands)) => {
                self.records += 1;
                self.end += self.line.len() as u64;
                self.revision = revision;
                Next::Record(commands)
            }
            Err(why) => Next::Damage(why),
        })
    }
    fn record(&self) -> Result<(u64, Vec<DocCommand>), &'static str> {
        #[derive(Deserialize)]
        struct Record<'a> {
            revision: Option<u64>,
            #[serde(borrow)]
            commands: Vec<Entry<'a>>,
        }
        #[derive(Deserialize)]
        struct Entry<'a> {
            #[serde(borrow)]
            command: &'a RawValue,
        }
        let record: Record =
            serde_json::from_slice(text(&self.line)?).map_err(|_| "the line is no record")?;
        let count = record.commands.len() as u64;
        let revision = match record.revision {
            None if self.in_base() => self.revision,
            Some(revision)
                if !self.in_base() && self.revision.checked_add(count) == Some(revision) =>
            {
                revision
            }
            _ => return Err("the revision does not follow the one before"),
        };
        let commands = record.commands.iter().map(|entry| {
            // A field that this build does not know can change what the command means.
            match runtime::decode("DocCommand", entry.command.get().as_bytes()) {
                Ok((command, 0)) => Ok(command),
                _ => Err("a command is not one of the contract"),
            }
        });
        Ok((revision, commands.collect::<Result<_, _>>()?))
    }
}

/// Reads up to the next line end, up to the limit or up to the end of the file.
fn next_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<()> {
    line.clear();
    input.take(LINE_BYTES as u64).read_until(b'\n', line)?;
    Ok(())
}

fn header(line: &[u8]) -> Result<Header, Unusable> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Magic {
        utai_journal: u32,
    }
    let corrupt = |why: &str| Unusable::Corrupt(why.into());
    let no_header = "the first line is no header";
    let json = text(line).map_err(corrupt)?;
    // First of all, since a newer version may have changed the meaning of everything else.
    let magic: Magic = serde_json::from_slice(json).map_err(|_| corrupt(no_header))?;
    if magic.utai_journal > FORMAT {
        return Err(Unusable::Newer(magic.utai_journal));
    }
    let header: Header = serde_json::from_slice(json).map_err(|_| corrupt(no_header))?;
    let good = header.utai_journal == FORMAT
        && valid_uuid(&header.document)
        && header.revision <= MAX_SAFE_INTEGER as u64;
    good.then_some(header).ok_or_else(|| corrupt(no_header))
}
