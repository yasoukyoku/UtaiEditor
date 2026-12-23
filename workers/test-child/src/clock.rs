// SPDX-License-Identifier: GPL-3.0-or-later
//! The writers of the clock record. Each kind takes the number of a record from its publisher, so that number and
//! pattern also agree on a record that somebody else has written before.
use std::{
    io,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    ClockFeed, ClockPublisher, ClockSection, ClockSectionName, RunId, clock_pattern::record,
    shared_clock::ClockWords,
};
use utai_protocol::clock::{ClockRecord, RECORD_BYTES, STATES_PLAYING, vector_record};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, HANDLE},
    System::{
        Memory::{FILE_MAP_READ, FILE_MAP_WRITE, MapViewOfFile},
        Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
    },
};

/// How often `paced` publishes.
const PACE: Duration = Duration::from_millis(10);
/// Frames a second of `paced`.
const RATE: u32 = 48_000;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Static,
    Sequence,
    Paced,
    /// Stores both sequence numbers before the payload.
    Early,
    /// Has the anchor frame of the record before it, under a right checksum.
    Mixed,
}
enum Place {
    Section(ClockSectionName),
    Run(RunId),
}
pub struct Options {
    kind: Kind,
    place: Place,
    /// The epoch of `static` and `paced`. The other kinds have the number of the record there.
    epoch: Option<u32>,
    notify: Duration,
}
pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let (mut kind, mut place, mut epoch, mut notify) = (None, None, None, None);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or("clockWriter option needs a value")?;
        match flag.as_str() {
            "--kind" if kind.is_none() => {
                kind = Some(match value.as_str() {
                    "static" => Kind::Static,
                    "sequence" => Kind::Sequence,
                    "paced" => Kind::Paced,
                    "early" => Kind::Early,
                    "mixed" => Kind::Mixed,
                    _ => return Err("unknown kind of clockWriter".into()),
                })
            }
            "--section" if place.is_none() => {
                place = Some(Place::Section(ClockSectionName::parse(&value)?))
            }
            "--run" if place.is_none() => place = Some(Place::Run(RunId::parse(&value)?)),
            "--epoch" if epoch.is_none() => {
                epoch = Some(value.parse().map_err(|_| "invalid epoch")?)
            }
            "--notify-ms" if notify.is_none() => {
                notify = Some(value.parse().map_err(|_| "invalid time of --notify-ms")?)
            }
            _ => return Err("unknown or repeated clockWriter option".into()),
        }
    }
    let kind = kind.ok_or("clockWriter needs --kind static|sequence|paced|early|mixed")?;
    let place = place.ok_or("clockWriter needs --section or --run")?;
    if epoch.is_some() && !matches!(kind, Kind::Static | Kind::Paced) {
        return Err("only static and paced take --epoch".into());
    }
    if notify.is_some() && matches!(place, Place::Section(_)) {
        return Err("--notify-ms needs --run".into());
    }
    Ok(Options {
        kind,
        place,
        epoch,
        notify: Duration::from_millis(notify.unwrap_or(0)),
    })
}

/// The course of `paced`: frame 0 is at `start`.
struct Course {
    start: i64,
    frequency: i64,
}
impl Course {
    fn now() -> Self {
        let mut frequency = 0;
        // SAFETY: The output is writable; the call cannot fail on the supported Windows versions.
        unsafe { QueryPerformanceFrequency(&mut frequency) };
        Self {
            start: counter(),
            frequency,
        }
    }
    fn record(&self, epoch: u32) -> ClockRecord {
        let anchor_qpc = counter();
        let ticks = i128::from(anchor_qpc - self.start) * i128::from(RATE);
        let frequency = i128::from(self.frequency);
        ClockRecord {
            seq_begin: 0,
            state: STATES_PLAYING as u8,
            flags: 0,
            hold_reason: 0,
            epoch,
            project_sample_rate_hz: RATE,
            // The nearest frame, so the anchor is at most half a frame away from the course.
            anchor_timeline_frame: ((ticks + frequency / 2) / frequency) as i64,
            anchor_qpc,
            qpc_frequency: self.frequency,
            rate: f64::from(RATE),
            loop_start_frame: 0,
            loop_end_frame: 0,
            tempo_map_revision: 0,
            output_latency_frames: 0,
            user_latency_offset_frames: 0,
            publisher_tick: 0,
            underruns: 0,
            rebuilds: 0,
            meter_range_start_frame: 0,
            meter_range_frames: 0,
            meter_peak_l_db: 0.0,
            meter_peak_r_db: 0.0,
        }
    }
}
fn counter() -> i64 {
    let mut counter = 0;
    // SAFETY: The output is writable; the call cannot fail on the supported Windows versions.
    unsafe { QueryPerformanceCounter(&mut counter) };
    counter
}

pub fn run(options: Options) -> io::Result<()> {
    let coded = |error: utai_protocol::types::ErrorObject| io::Error::other(error.english_detail);
    let (sender, views) = mpsc::channel();
    match &options.place {
        Place::Section(name) => {
            let mut section = ClockSection::create_named(name.clone(), "audio").map_err(coded)?;
            let publisher = section.publisher().unwrap();
            write(&options, publisher, name.as_str(), || (), &views)
        }
        Place::Run(run) => {
            let words = Arc::<ClockWords>::default();
            let feed = ClockFeed::start(run, words.clone()).map_err(coded)?;
            thread::spawn(move || read_handles(&sender));
            let mut noticed: Option<Instant> = None;
            let changed = || {
                if noticed.is_none_or(|last| last.elapsed() >= options.notify) {
                    feed.changed();
                    noticed = Some(Instant::now());
                }
            };
            let publisher = ClockPublisher::new(&words);
            write(&options, publisher, run.as_str(), changed, &views)
        }
    }
}
/// Writes for as long as the process lives. `views` brings further records to write to, the newest instead of the last.
fn write(
    options: &Options,
    mut publisher: ClockPublisher<'_>,
    name: &str,
    mut changed: impl FnMut(),
    views: &mpsc::Receiver<&'static ClockWords>,
) -> ! {
    let course = Course::now();
    if options.kind == Kind::Paced {
        println!("paced {} {} {RATE}", course.start, course.frequency);
    }
    next(options, &course, &mut publisher);
    changed();
    println!("ready {name}");
    let mut due = Instant::now();
    let mut mapped = None;
    loop {
        let view = match options.kind {
            // Its one record stands still, so it has something to do only for a new view.
            Kind::Static => Some(views.recv().unwrap_or_else(|_| crate::idle())),
            Kind::Paced => {
                // After a pause of the process it goes on from now and does not catch up.
                let now = Instant::now();
                due = now.max(due + PACE);
                thread::sleep(due - now);
                views.try_recv().ok()
            }
            _ => views.try_recv().ok(),
        };
        let new = view.is_some();
        if let Some(view) = view {
            mapped = Some(ClockPublisher::new(view));
        }
        if options.kind != Kind::Static {
            next(options, &course, &mut publisher);
            changed();
        }
        if let Some(mapped) = &mut mapped {
            next(options, &course, mapped);
        }
        if new {
            println!("mapped");
        }
    }
}
/// Writes the next record of the kind.
fn next(options: &Options, course: &Course, publisher: &mut ClockPublisher<'_>) {
    let k = publisher.sequence().wrapping_add(1);
    match options.kind {
        Kind::Static => {
            let mut vector = vector_record();
            vector.epoch = options.epoch.unwrap_or(vector.epoch);
            // A fresh record gets the number of the vector, 42.
            for _ in 0..41 {
                publisher.prepare(&vector);
            }
            publisher.publish(&vector);
        }
        Kind::Sequence => {
            publisher.publish(&record(k));
        }
        Kind::Paced => {
            publisher.publish(&course.record(options.epoch.unwrap_or(1)));
        }
        Kind::Early => {
            let write = publisher.prepare(&record(k));
            write.store_begin();
            write.store_end();
            // A reader has time for a whole read of the old payload and of a half new one, also when it shares the
            // processor with this thread.
            thread::yield_now();
            write.store_range(0..RECORD_BYTES / 8);
            thread::yield_now();
            write.store_range(RECORD_BYTES / 8..RECORD_BYTES / 4);
        }
        Kind::Mixed => {
            let mut mixed = record(k);
            mixed.anchor_timeline_frame = record(k.wrapping_sub(1)).anchor_timeline_frame;
            publisher.publish(&mixed);
        }
    }
}
/// Each line of standard input is a handle of this process to a section. Its second record goes to the writer.
fn read_handles(views: &mpsc::Sender<&'static ClockWords>) {
    for line in io::stdin().lines().map_while(Result::ok) {
        let Ok(handle) = line.trim().parse::<usize>() else {
            eprintln!("clockWriter reads handle values, not {line}");
            std::process::exit(1);
        };
        match second_record(handle as HANDLE) {
            Ok(view) => {
                let _ = views.send(view);
            }
            Err(number) => println!("refused {number}"),
        }
    }
}
/// The bytes 128 to 255 of the section, writable, or the Win32 number of the refusal. The handle is closed.
fn second_record(section: HANDLE) -> Result<&'static ClockWords, u32> {
    // A view cannot begin at byte 128, so it is one of the whole section.
    // SAFETY: Windows checks the value and its rights, and makes a new view or none.
    let view = unsafe { MapViewOfFile(section, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, 0) };
    // SAFETY: The number of the call before is read at once.
    let number = unsafe { GetLastError() };
    // SAFETY: Who sent the value has made the handle for this process, which owns it.
    unsafe { CloseHandle(section) };
    if view.Value.is_null() {
        return Err(number);
    }
    // SAFETY: A view begins at a page and holds whole pages, so these aligned bytes are in it. It is never unmapped.
    // The words are atomic, and this process is their only writer.
    Ok(unsafe { &*view.Value.byte_add(RECORD_BYTES).cast::<ClockWords>() })
}
