// SPDX-License-Identifier: GPL-3.0-or-later
//! A reader for the few facts that a dump holds about its process. It is no debugger: it tells the guardian whose dump
//! was written, and the tests whether a dump is whole.
//!
//! The input can come from anywhere, so every place that the file names is checked against its length before it is read.
//! Refused are files that are cut inside their header, their streams, the stacks and registers of their threads or the
//! memory they list, files larger than the format can address, and files whose numbers cannot be true. The format is
//! `MINIDUMP_HEADER` and what follows it in minidumpapiset.h.
use crate::bytes::{take, u32_at, u64_at};
use std::io::{self, Read, Seek, SeekFrom};

/// The largest file that is read as a dump: a place in this format is a 32-bit number.
pub const DUMP_MAX_BYTES: u64 = u32::MAX as u64;

/// A dump of Windows has about 15 streams.
const MAX_STREAMS: u32 = 256;
/// The most threads, and the most ranges of memory. A dump of our kind has one range for each stack and a few more.
const MAX_ENTRIES: u32 = 65_536;

const SIGNATURE: [u8; 4] = *b"MDMP";
/// The low half of the version. The high half is private to the writer.
const VERSION: u32 = 0xA793;
const HEADER_BYTES: usize = 32;
const DIRECTORY_BYTES: usize = 12;

const THREAD_LIST: u32 = 3;
const MEMORY_LIST: u32 = 5;
const EXCEPTION: u32 = 6;
const MISC_INFO: u32 = 15;

const THREAD_BYTES: usize = 48;
const MEMORY_BYTES: usize = 16;
const EXCEPTION_BYTES: u32 = 168;
const MISC_INFO_BYTES: u32 = 24;
/// `MINIDUMP_MISC1_PROCESS_ID`: the stream holds the pid.
const MISC_HAS_PID: u32 = 1;

/// What a dump says about its process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DumpFacts {
    /// The length of the file.
    pub bytes: u64,
    pub pid: Option<u32>,
    /// The thread and the code of the exception. `None` for a dump without one, such as that of a process that hangs.
    pub thread_id: Option<u32>,
    pub exception_code: Option<u32>,
    /// Every thread in the dump.
    pub threads: Vec<u32>,
}

/// Reads the facts of a whole dump. `source` is read from its first byte, wherever it stands, and stands anywhere
/// afterwards. What is not a whole dump is an [`io::ErrorKind::InvalidData`]; other errors are those of `source`.
pub fn read_dump<R: Read + Seek>(source: &mut R) -> io::Result<DumpFacts> {
    let mut dump = Dump {
        length: source.seek(SeekFrom::End(0))?,
        source,
    };
    if dump.length > DUMP_MAX_BYTES {
        return Err(refused("the file is too large for a dump"));
    }
    let header = dump.read(Place {
        offset: 0,
        bytes: HEADER_BYTES as u32,
    })?;
    if take(&header, 0) != Some(SIGNATURE) {
        return Err(refused("the file has no signature of a dump"));
    }
    if number(&header, 4)? & 0xFFFF != VERSION {
        return Err(refused("the dump has an unknown version"));
    }
    let streams = number(&header, 8)?;
    if !(1..=MAX_STREAMS).contains(&streams) {
        return Err(refused("the dump has an impossible number of streams"));
    }
    let directory = dump.read(Place {
        offset: number(&header, 12)?,
        bytes: streams * DIRECTORY_BYTES as u32,
    })?;
    let mut found = Streams::default();
    for entry in directory.as_chunks::<DIRECTORY_BYTES>().0 {
        let place = Place::at(entry, 4)?;
        dump.check(place)?;
        let slot = match number(entry, 0)? {
            THREAD_LIST => &mut found.threads,
            MEMORY_LIST => &mut found.memory,
            EXCEPTION => &mut found.exception,
            MISC_INFO => &mut found.misc,
            _ => continue,
        };
        if slot.replace(place).is_some() {
            return Err(refused("the dump has a stream twice"));
        }
    }

    let mut facts = DumpFacts {
        bytes: dump.length,
        pid: None,
        thread_id: None,
        exception_code: None,
        threads: Vec::new(),
    };
    if let Some(place) = found.threads {
        for thread in dump
            .list(place, THREAD_BYTES)?
            .as_chunks::<THREAD_BYTES>()
            .0
        {
            // The stack and the registers.
            dump.check(Place::at(thread, 32)?)?;
            dump.check(Place::at(thread, 40)?)?;
            facts.threads.push(number(thread, 0)?);
        }
    }
    if let Some(place) = found.memory {
        for range in dump
            .list(place, MEMORY_BYTES)?
            .as_chunks::<MEMORY_BYTES>()
            .0
        {
            let place = Place::at(range, 8)?;
            dump.check(place)?;
            if u64_at(range, 0).is_none_or(|start| start.checked_add(place.bytes.into()).is_none())
            {
                return Err(refused("the dump lists memory that cannot exist"));
            }
        }
    }
    if let Some(place) = found.exception {
        let exception = dump.start_of(place, EXCEPTION_BYTES)?;
        dump.check(Place::at(&exception, 160)?)?;
        facts.thread_id = Some(number(&exception, 0)?);
        facts.exception_code = Some(number(&exception, 8)?);
    }
    if let Some(place) = found.misc {
        let misc = dump.start_of(place, MISC_INFO_BYTES)?;
        if number(&misc, 4)? & MISC_HAS_PID != 0 {
            facts.pid = Some(number(&misc, 8)?);
        }
    }
    Ok(facts)
}

/// The streams that the reader looks into.
#[derive(Default)]
struct Streams {
    threads: Option<Place>,
    memory: Option<Place>,
    exception: Option<Place>,
    misc: Option<Place>,
}

/// `MINIDUMP_LOCATION_DESCRIPTOR`: a part of the file.
#[derive(Clone, Copy)]
struct Place {
    offset: u32,
    bytes: u32,
}

impl Place {
    /// The descriptor at `offset`: the size, then the place.
    fn at(bytes: &[u8], offset: usize) -> io::Result<Self> {
        Ok(Self {
            bytes: number(bytes, offset)?,
            offset: number(bytes, offset + 4)?,
        })
    }
}

struct Dump<'a, R> {
    source: &'a mut R,
    length: u64,
}

impl<R: Read + Seek> Dump<'_, R> {
    /// Refuses a part that does not lie in the file. An empty part lies nowhere.
    fn check(&self, place: Place) -> io::Result<()> {
        if place.bytes != 0 && u64::from(place.offset) + u64::from(place.bytes) > self.length {
            return Err(refused("the dump is cut"));
        }
        Ok(())
    }

    fn read(&mut self, place: Place) -> io::Result<Vec<u8>> {
        self.check(place)?;
        let mut bytes = vec![0; place.bytes as usize];
        self.source.seek(SeekFrom::Start(place.offset.into()))?;
        self.source.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    /// The first `bytes` of a stream that must have at least so many.
    fn start_of(&mut self, stream: Place, bytes: u32) -> io::Result<Vec<u8>> {
        if stream.bytes < bytes {
            return Err(refused("the dump has a stream that is too short"));
        }
        self.read(Place { bytes, ..stream })
    }

    /// The entries of a stream that begins with their number.
    fn list(&mut self, stream: Place, entry: usize) -> io::Result<Vec<u8>> {
        let count = number(&self.start_of(stream, 4)?, 0)?;
        if count > MAX_ENTRIES {
            return Err(refused("the dump has a list that is too long"));
        }
        let bytes = count * entry as u32;
        if stream.bytes - 4 < bytes {
            return Err(refused("the dump has a list that does not fit its stream"));
        }
        // The stream lies in the file, so its end is at most the length of the file, a 32-bit number.
        self.read(Place {
            offset: stream.offset + 4,
            bytes,
        })
    }
}

fn number(bytes: &[u8], offset: usize) -> io::Result<u32> {
    u32_at(bytes, offset).ok_or_else(|| refused("the dump is cut"))
}

fn refused(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
