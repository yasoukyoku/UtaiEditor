// SPDX-License-Identifier: MIT OR Apache-2.0
//! A single publisher and read-only consumers of the contract's 128-byte record.
use std::{
    ops::Range,
    sync::atomic::{AtomicU32, Ordering, fence},
};
use utai_protocol::{
    clock::{ClockRecord, DecodeError, RECORD_BYTES, SEQ_BEGIN_OFFSET, SEQ_END_OFFSET},
    constants,
};
pub type ClockWords = [AtomicU32; RECORD_BYTES / 4];
const BEGIN: usize = SEQ_BEGIN_OFFSET / 4;
const END: usize = SEQ_END_OFFSET / 4;
#[derive(Debug, Clone, Copy)]
pub enum PublishStep {
    Begin,
    FirstPayload,
    SecondPayload,
    End,
}
pub const PUBLISH_STEPS: [PublishStep; 4] = [
    PublishStep::Begin,
    PublishStep::FirstPayload,
    PublishStep::SecondPayload,
    PublishStep::End,
];
#[derive(Debug, Clone, Copy)]
pub enum ReadStep {
    End,
    FirstPayload,
    SecondPayload,
    Begin,
}
pub const READ_STEPS: [ReadStep; 4] = [
    ReadStep::End,
    ReadStep::FirstPayload,
    ReadStep::SecondPayload,
    ReadStep::Begin,
];

/// Exactly one publisher may write a view. Run on the audio publisher thread,
/// never in the device callback (ADR-0008 item 18). Publication neither allocates,
/// locks nor calls the system. Sequence ownership belongs to this publisher.
pub struct ClockPublisher<'a> {
    view: &'a ClockWords,
    sequence: u32,
}
impl<'a> ClockPublisher<'a> {
    /// Resume the last published sequence, or start at zero on a fresh record.
    pub fn new(view: &'a ClockWords) -> Self {
        Self {
            view,
            sequence: view[END].load(Ordering::Relaxed),
        }
    }
    /// The number of the last record that was prepared here, or found on the view before that.
    pub fn sequence(&self) -> u32 {
        self.sequence
    }
    /// Prepare all bytes and the checksum before making any store visible.
    pub fn prepare(&mut self, record: &ClockRecord) -> ClockWrite<'a> {
        self.sequence = self.sequence.wrapping_add(1);
        let bytes = record.encode();
        let mut words = [0; 32];
        for (word, bytes) in words.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*bytes);
        }
        words[BEGIN] = self.sequence;
        words[END] = self.sequence;
        ClockWrite {
            view: self.view,
            words,
        }
    }
    pub fn publish(&mut self, record: &ClockRecord) -> u32 {
        let prepared = self.prepare(record);
        for step in PUBLISH_STEPS {
            prepared.step(step);
        }
        self.sequence
    }
}
// Why the fences make a passed sequence check imply a whole record, under the Rust
// memory model. No test shows this on x86-64: the hardware keeps stores in order
// and loads in order, so the tests also pass without any fence.
// - The reader loads seqEnd = k and then runs fence(Acquire). The value k comes from
//   the Release store of seqEnd that ends record k, so that store synchronizes with
//   the fence: every store of record k, and of every earlier record, happens before
//   the payload loads, which therefore see record k's words or later ones.
// - Suppose a payload load sees a word of a later record j. The writer stored that
//   word after seqBegin = j and fence(Release); the reader runs fence(Acquire) after
//   the payload loads and before it loads seqBegin. The two fences synchronize, so
//   the load of seqBegin sees j or a later number, never k, and the check fails.
// - Otherwise every payload word is record k's, and seqBegin = k accepts a whole
//   record. The 32-bit sequence would need 2^32 publications during one read to
//   come back to k.
/// Publication steps are also used by deterministic ordering tests. Complete
/// all steps in PUBLISH_STEPS before starting another record on this view.
pub struct ClockWrite<'a> {
    view: &'a ClockWords,
    words: [u32; 32],
}
impl ClockWrite<'_> {
    pub fn store_begin(&self) {
        self.view[BEGIN].store(self.words[BEGIN], Ordering::Relaxed);
        fence(Ordering::Release);
    }
    pub fn store_range(&self, range: Range<usize>) {
        for i in range {
            if i != BEGIN && i != END {
                self.view[i].store(self.words[i], Ordering::Relaxed);
            }
        }
    }
    pub fn store_end(&self) {
        self.view[END].store(self.words[END], Ordering::Release);
    }
    pub fn step(&self, step: PublishStep) {
        match step {
            PublishStep::Begin => self.store_begin(),
            PublishStep::FirstPayload => self.store_range(0..16),
            PublishStep::SecondPayload => self.store_range(16..32),
            PublishStep::End => self.store_end(),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockReadError {
    NoRecord,
    Invalid(DecodeError),
}
impl ClockReadError {
    fn index(self) -> usize {
        match self {
            Self::NoRecord => 0,
            Self::Invalid(DecodeError::Magic) => 1,
            Self::Invalid(DecodeError::Version) => 2,
            Self::Invalid(DecodeError::Size) => 3,
            Self::Invalid(DecodeError::Sequence) => 4,
            Self::Invalid(DecodeError::Reserved) => 5,
            Self::Invalid(DecodeError::Crc) => 6,
        }
    }
}
/// Snapshot steps deliberately use only Relaxed loads: a mapped view may be
/// read-only. Acquire fences order the payload after seqEnd and before seqBegin.
#[derive(Default)]
pub struct ClockLoad {
    words: [u32; 32],
}
impl ClockLoad {
    pub fn load_end(&mut self, view: &ClockWords) {
        self.words[END] = view[END].load(Ordering::Relaxed);
        fence(Ordering::Acquire);
    }
    pub fn load_range(&mut self, view: &ClockWords, range: Range<usize>) {
        for i in range {
            if i != BEGIN && i != END {
                self.words[i] = view[i].load(Ordering::Relaxed);
            }
        }
    }
    pub fn load_begin(&mut self, view: &ClockWords) {
        fence(Ordering::Acquire);
        self.words[BEGIN] = view[BEGIN].load(Ordering::Relaxed);
    }
    pub fn step(&mut self, view: &ClockWords, step: ReadStep) {
        match step {
            ReadStep::End => self.load_end(view),
            ReadStep::FirstPayload => self.load_range(view, 0..16),
            ReadStep::SecondPayload => self.load_range(view, 16..32),
            ReadStep::Begin => self.load_begin(view),
        }
    }
    pub fn bytes(&self) -> [u8; RECORD_BYTES] {
        let mut bytes = [0; RECORD_BYTES];
        for (word, bytes) in self.words.iter().zip(bytes.as_chunks_mut::<4>().0) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }
    pub fn sequences(&self) -> (u32, u32) {
        (self.words[BEGIN], self.words[END])
    }
    pub fn finish(&self) -> Result<ClockRecord, ClockReadError> {
        let bytes = self.bytes();
        if bytes.iter().all(|byte| *byte == 0) {
            return Err(ClockReadError::NoRecord);
        }
        ClockRecord::decode(&bytes).map_err(ClockReadError::Invalid)
    }
}
#[derive(Debug, Clone, Default)]
pub struct ClockReadCounters {
    pub attempts: u64,
    pub accepted: u64,
    pub exhausted_reads: u64,
    pub retained_reads: u64,
    failures: [u64; 7],
}
impl ClockReadCounters {
    pub fn failures(&self, error: ClockReadError) -> u64 {
        self.failures[error.index()]
    }
}
pub struct ClockReader<'a> {
    view: &'a ClockWords,
    last_good: Option<ClockRecord>,
    counters: ClockReadCounters,
}
impl<'a> ClockReader<'a> {
    pub fn new(view: &'a ClockWords) -> Self {
        Self {
            view,
            last_good: None,
            counters: ClockReadCounters::default(),
        }
    }
    /// One snapshot attempt, reporting the first failed layout, sequence or checksum check.
    pub fn attempt(&self) -> Result<ClockRecord, ClockReadError> {
        let mut load = ClockLoad::default();
        for step in READ_STEPS {
            load.step(self.view, step);
        }
        load.finish()
    }
    pub fn read(&mut self) -> Option<&ClockRecord> {
        for _ in 0..constants::CLOCK_READ_ATTEMPTS {
            self.counters.attempts += 1;
            match self.attempt() {
                Ok(record) => {
                    self.counters.accepted += 1;
                    self.last_good = Some(record);
                    return self.last_good.as_ref();
                }
                Err(error) => self.counters.failures[error.index()] += 1,
            }
        }
        self.counters.exhausted_reads += 1;
        self.counters.retained_reads += u64::from(self.last_good.is_some());
        self.last_good.as_ref()
    }
    pub fn counters(&self) -> &ClockReadCounters {
        &self.counters
    }
}
