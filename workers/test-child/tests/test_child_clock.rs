// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use std::{
    io::{self, BufRead, BufReader, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::{ChildStdin, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use support::{Guard, HANG};
use utai_ipc::{
    ClockPublisher, ClockReadError, ClockReader, ClockSection, Decoder, Frame, RunId,
    clock_pattern,
    pipe::{PipeName, PipeReader, PipeSuffix, PipeWriter, connect},
    shared_clock::ClockWords,
    transport::DeadlineRead,
};
use utai_protocol::{
    clock::{ClockRecord, DecodeError, RECORD_BYTES, vector_record},
    constants::CLOCK_SECTION_PREFIX,
};
use windows_sys::Win32::{
    Foundation::{
        CompareObjectHandles, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, INVALID_HANDLE_VALUE,
    },
    System::{Memory::*, Threading::GetCurrentProcess},
};

struct Writer {
    guard: Guard,
    lines: mpsc::Receiver<String>,
}
impl Writer {
    fn spawn(args: &[&str], stdin: Stdio) -> Self {
        let guard = Guard::spawn(
            Command::new(env!("CARGO_BIN_EXE_test-child"))
                .arg("clockWriter")
                .args(args)
                .stdin(stdin)
                .stdout(Stdio::piped())
                .stderr(Stdio::null()),
        );
        let stdout = guard.child.lock().unwrap().stdout.take().unwrap();
        let (sent, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let _ = sent.send(line.unwrap());
            }
        });
        Self { guard, lines }
    }
    fn line(&self) -> String {
        self.lines
            .recv_timeout(HANG)
            .expect("clock writer line deadline")
    }
    fn stdin(&self) -> ChildStdin {
        self.guard.child.lock().unwrap().stdin.take().unwrap()
    }
    /// Gives the process a handle to the section with this access. The result is its value there.
    fn give(&self, section: &OwnedHandle, access: FILE_MAP) -> usize {
        self.duplicate(section, access).unwrap()
    }
    fn duplicate(&self, section: &OwnedHandle, access: FILE_MAP) -> io::Result<usize> {
        let mut value = std::ptr::null_mut();
        // SAFETY: This process, the section and the child are held, and the output is writable.
        let done = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                section.as_raw_handle(),
                self.guard.child.lock().unwrap().as_raw_handle(),
                &mut value,
                access,
                0,
                0,
            )
        };
        if done == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(value as usize)
    }
    /// Whether this value is a handle to the section in the process. Another object can get the value of a closed handle.
    fn has(&self, value: usize, section: &OwnedHandle) -> bool {
        let mut copy = std::ptr::null_mut();
        // SAFETY: Both processes are held and the output is writable; Windows checks the value.
        let done = unsafe {
            DuplicateHandle(
                self.guard.child.lock().unwrap().as_raw_handle(),
                value as HANDLE,
                GetCurrentProcess(),
                &mut copy,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if done == 0 {
            return false;
        }
        // SAFETY: The copy is new and has no other owner.
        let copy = unsafe { OwnedHandle::from_raw_handle(copy) };
        // SAFETY: Both handles are held.
        unsafe { CompareObjectHandles(copy.as_raw_handle(), section.as_raw_handle()) != 0 }
    }
}
fn section_writer(kind: &str) -> (Writer, String) {
    let name = format!(
        "{CLOCK_SECTION_PREFIX}{}-clock-0123456789abcdef",
        RunId::generate().unwrap()
    );
    let writer = Writer::spawn(&["--kind", kind, "--section", &name], Stdio::null());
    assert_eq!(writer.line(), format!("ready {name}"));
    (writer, name)
}
/// An unnamed section for two records, as a web engine makes one, with the view of this process.
struct Shared {
    handle: OwnedHandle,
    records: &'static [ClockWords; 2],
}
impl Shared {
    fn new() -> Self {
        // SAFETY: A new section of the page file, without a name and of a fixed size.
        let raw = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                2 * RECORD_BYTES as u32,
                std::ptr::null(),
            )
        };
        assert!(!raw.is_null(), "{}", io::Error::last_os_error());
        // SAFETY: The new handle has no other owner.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        // SAFETY: The section is live and allows a writable view.
        let view = unsafe { MapViewOfFile(raw, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, 0) };
        assert!(!view.Value.is_null(), "{}", io::Error::last_os_error());
        Self {
            handle,
            // SAFETY: The page-aligned view holds both records and stays until the test process ends.
            records: unsafe { &*view.Value.cast() },
        }
    }
}
/// A client of the clock pipe.
struct Client {
    run: RunId,
    input: PipeReader,
    _output: PipeWriter,
    decoder: Decoder,
    /// When it connected or began its last read.
    read: Instant,
}
impl Client {
    fn connect(run: &RunId) -> Self {
        let read = Instant::now();
        let name = PipeName::new(run, PipeSuffix::AudioClock);
        let (input, output, _) = connect(&name, "test", Some("audio"), Some(read + HANG))
            .unwrap()
            .split();
        Self {
            run: run.clone(),
            input,
            _output: output,
            decoder: Decoder::new(1024, "audio"),
            read,
        }
    }
    /// The next records, at least this many.
    fn records(&mut self, count: usize) -> Vec<ClockRecord> {
        let limit = Some(Instant::now() + HANG);
        let mut records = Vec::new();
        while records.len() < count {
            let mut buffer = [0; 1024];
            let before = std::mem::replace(&mut self.read, Instant::now());
            let n = self.input.read(&mut buffer, limit).unwrap();
            if n == 0 {
                // The writer lets go of a client that does not read for a second, as this one on a busy machine.
                let late = before.elapsed() >= Duration::from_secs(1);
                assert!(late, "the writer let go of its client");
                *self = Self::connect(&self.run);
                continue;
            }
            for frame in self.decoder.feed(&buffer[..n]) {
                let Ok(Frame::Clock(bytes)) = frame else {
                    panic!("not a clock frame: {frame:?}");
                };
                records.push(ClockRecord::decode(&bytes).unwrap());
            }
        }
        records
    }
}

#[test]
fn static_clock_writer_matches_all_vector_bytes() {
    let (writer, name) = section_writer("static");
    let section = ClockSection::open(&name, "audio", "test").unwrap();
    let record = section.reader().attempt().unwrap();
    assert_eq!(
        &record.encode(),
        include_bytes!("../../../protocol/vectors/clock-good.bin")
    );
    writer.guard.check();
}
#[test]
fn sequence_clock_writer_has_no_accepted_torn_fields() {
    let (writer, name) = section_writer("sequence");
    let guard = writer.guard;
    let section = ClockSection::open(&name, "audio", "test").unwrap();
    let reader = section.reader();
    let (mut accepted, mut wrong, mut control_wrong) = (0u64, 0u64, 0u64);
    let mut distinct = std::collections::HashSet::new();
    let deadline = Instant::now() + HANG;
    let started = Instant::now();
    for n in 0..1_000_000 {
        if n % 4096 == 0 {
            assert!(Instant::now() < deadline, "clock reads deadline");
            guard.check();
        }
        if let Ok(record) = reader.attempt() {
            accepted += 1;
            wrong += u64::from(record != clock_pattern::record(record.seq_begin));
            let mut control = clock_pattern::record(record.seq_begin.wrapping_add(1));
            control.seq_begin = record.seq_begin;
            control_wrong += u64::from(record != control);
            distinct.insert(record.seq_begin);
        }
    }
    println!(
        "clock writer: reads=1000000 accepted={accepted} accepted_fields_wrong={wrong} control_fields_wrong={control_wrong} distinct_sequences={} elapsed_ms={}",
        distinct.len(),
        started.elapsed().as_millis()
    );
    assert!(
        guard.child.lock().unwrap().try_wait().unwrap().is_none(),
        "writer ended during reads"
    );
    assert_eq!(wrong, 0);
    assert!(accepted > 0 && distinct.len() > 1 && control_wrong > 0);
}
#[test]
fn a_reader_sees_that_the_early_writer_is_wrong() {
    let (writer, name) = section_writer("early");
    let section = ClockSection::open(&name, "audio", "test").unwrap();
    let reader = section.reader();
    let deadline = Instant::now() + HANG;
    let (mut checksum_wrong, mut fields_wrong) = (0u64, 0u64);
    while checksum_wrong == 0 || fields_wrong == 0 {
        assert!(
            Instant::now() < deadline,
            "checksum_wrong={checksum_wrong} fields_wrong={fields_wrong}"
        );
        match reader.attempt() {
            Err(ClockReadError::Invalid(DecodeError::Crc)) => checksum_wrong += 1,
            Ok(record) if record != clock_pattern::record(record.seq_begin) => fields_wrong += 1,
            _ => {}
        }
    }
    writer.guard.check();
}
#[test]
fn the_mixed_writer_sends_one_wrong_field_under_a_right_checksum() {
    let run = RunId::generate().unwrap();
    let args = ["--kind", "mixed", "--run", run.as_str()];
    let writer = Writer::spawn(&args, Stdio::null());
    assert_eq!(writer.line(), format!("ready {run}"));
    for mut record in Client::connect(&run).records(100) {
        let k = record.seq_begin;
        let before = clock_pattern::record(k - 1).anchor_timeline_frame;
        assert_eq!(record.anchor_timeline_frame, before);
        record.anchor_timeline_frame = clock_pattern::record(k).anchor_timeline_frame;
        assert_eq!(record, clock_pattern::record(k));
    }
}
#[test]
fn the_paced_writer_keeps_to_the_course_that_it_prints() {
    let run = RunId::generate().unwrap();
    let args = ["--kind", "paced", "--epoch", "3", "--run", run.as_str()];
    // Its standard input has ended, as with a child of the guardian. That changes nothing.
    let writer = Writer::spawn(&args, Stdio::null());
    let paced = writer.line();
    let numbers: Vec<i64> = paced
        .strip_prefix("paced ")
        .expect(&paced)
        .split(' ')
        .map(|number| number.parse().unwrap())
        .collect();
    let [start, frequency, rate] = numbers[..] else {
        panic!("{paced}");
    };
    assert_eq!(rate, 48_000);
    assert_eq!(writer.line(), format!("ready {run}"));
    let records = Client::connect(&run).records(20);
    for record in &records {
        assert_eq!((record.epoch, record.state), (3, 1));
        assert_eq!((record.rate, record.qpc_frequency), (48_000.0, frequency));
        let seconds = (record.anchor_qpc - start) as f64 / frequency as f64;
        let away = record.anchor_timeline_frame as f64 - seconds * 48_000.0;
        assert!(away.abs() <= 0.51, "{away} frames away: {record:?}");
    }
    // A record that is late shortens only the step after it, by one step at most, so on a loaded machine too this
    // many steps take more than nine tenths of their time.
    let ticks = records[19].anchor_qpc - records[0].anchor_qpc;
    let steps = i64::from(records[19].seq_begin - records[0].seq_begin);
    assert!(
        steps >= 19 && ticks * 1000 >= steps * 9 * frequency,
        "{steps} steps in {ticks} ticks"
    );
}
#[test]
fn the_writer_notifies_no_more_often_than_it_is_told_to() {
    let run = RunId::generate().unwrap();
    let args = [
        "--kind",
        "sequence",
        "--run",
        run.as_str(),
        "--notify-ms",
        "20",
    ];
    let writer = Writer::spawn(&args, Stdio::null());
    assert_eq!(writer.line(), format!("ready {run}"));
    // One record comes with the connection, one for a notice from before it and one for the next notice, which may
    // come at once. Each of the other nine waits for its own.
    let connected = Instant::now();
    Client::connect(&run).records(12);
    let elapsed = connected.elapsed();
    assert!(elapsed >= Duration::from_millis(9 * 20), "{elapsed:?}");
}
#[test]
fn a_writer_of_a_run_also_writes_to_the_section_that_it_is_given() {
    let run = RunId::generate().unwrap();
    let args = ["--kind", "sequence", "--run", run.as_str()];
    let writer = Writer::spawn(&args, Stdio::piped());
    assert_eq!(writer.line(), format!("ready {run}"));
    let mut stdin = writer.stdin();
    let shared = Shared::new();
    // Somebody has used the record before, so its numbers do not begin at 1.
    let mut before = ClockPublisher::new(&shared.records[1]);
    for _ in 0..5 {
        before.publish(&vector_record());
    }
    let read_only = writer.give(&shared.handle, FILE_MAP_READ);
    writeln!(stdin, "{read_only}").unwrap();
    assert_eq!(writer.line(), "refused 5");
    let value = writer.give(&shared.handle, FILE_MAP_READ | FILE_MAP_WRITE);
    writeln!(stdin, "{value}").unwrap();
    assert_eq!(writer.line(), "mapped");
    let mut reader = ClockReader::new(&shared.records[1]);
    let mut first = None;
    let deadline = Instant::now() + HANG;
    loop {
        assert!(Instant::now() < deadline, "the mapped record stands still");
        // The writer is fast enough to disturb every attempt of a read, also of the first one.
        let Some(record) = reader.read() else {
            continue;
        };
        assert_eq!(*record, clock_pattern::record(record.seq_begin));
        assert!(record.seq_begin > 5);
        if record.seq_begin > *first.get_or_insert(record.seq_begin) {
            break;
        }
    }
    assert_eq!(
        ClockReader::new(&shared.records[0]).attempt(),
        Err(ClockReadError::NoRecord)
    );
    // The pipe goes on beside it. A new client gets one record in any case.
    Client::connect(&run).records(2);
}
#[test]
fn a_static_writer_gives_its_record_to_each_section_and_closes_the_handles() {
    let run = RunId::generate().unwrap();
    let args = ["--kind", "static", "--epoch", "9", "--run", run.as_str()];
    let writer = Writer::spawn(&args, Stdio::piped());
    assert_eq!(writer.line(), format!("ready {run}"));
    let mut stdin = writer.stdin();
    let mut expected = vector_record();
    expected.epoch = 9;
    assert_eq!(Client::connect(&run).records(1), [expected.clone()]);
    for _ in 0..2 {
        let shared = Shared::new();
        let value = writer.give(&shared.handle, FILE_MAP_READ | FILE_MAP_WRITE);
        assert!(writer.has(value, &shared.handle));
        writeln!(stdin, "{value}").unwrap();
        assert_eq!(writer.line(), "mapped");
        assert!(!writer.has(value, &shared.handle));
        let reader = ClockReader::new(&shared.records[1]);
        assert_eq!(reader.attempt().as_ref(), Ok(&expected));
    }
    writeln!(stdin, "no number").unwrap();
    assert_eq!(writer.guard.wait().code(), Some(1));
}
