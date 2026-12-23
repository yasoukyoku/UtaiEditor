// SPDX-License-Identifier: MIT OR Apache-2.0
#![cfg(windows)]
#[path = "support/clock.rs"]
mod pattern;
mod support;
use std::{
    collections::VecDeque,
    io::ErrorKind,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    ClockFeed, ClockPublisher, Decoder, Frame, RunId,
    pipe::{PipeName, PipeReader, PipeSuffix, PipeWriter, connect},
    shared_clock::ClockWords,
    transport::{DeadlineRead, DeadlineWrite},
};
use utai_protocol::clock::ClockRecord;

fn soon() -> Option<Instant> {
    Some(Instant::now() + Duration::from_secs(10))
}
struct Client {
    input: PipeReader,
    output: PipeWriter,
    decoder: Decoder,
    records: VecDeque<u32>,
}
impl Client {
    fn connect(run: &RunId) -> Self {
        let name = PipeName::new(run, PipeSuffix::AudioClock);
        let (input, output, _) = connect(&name, "shell", Some("audio"), soon())
            .unwrap()
            .split();
        Self {
            input,
            output,
            decoder: Decoder::new(1024, "audio"),
            records: VecDeque::new(),
        }
    }
    /// Take at most this many bytes from the pipe. The result is false at its end.
    fn take(&mut self, bytes: usize) -> bool {
        let mut buffer = [0; 1024];
        let n = self.input.read(&mut buffer[..bytes], soon()).unwrap();
        for frame in self.decoder.feed(&buffer[..n]) {
            let Ok(Frame::Clock(bytes)) = frame else {
                panic!("not a clock frame: {frame:?}");
            };
            let record = ClockRecord::decode(&bytes).unwrap();
            assert_eq!(record, pattern::record(record.seq_begin));
            self.records.push_back(record.seq_begin);
        }
        n > 0
    }
    /// The number of the next record, or None at the end of the pipe.
    fn next(&mut self) -> Option<u32> {
        while self.records.is_empty() {
            if !self.take(1024) {
                return None;
            }
        }
        self.records.pop_front()
    }
}
fn publish(publisher: &mut ClockPublisher<'_>, feed: &ClockFeed) -> u32 {
    let k = publisher.sequence() + 1;
    assert_eq!(publisher.publish(&pattern::record(k)), k);
    feed.changed();
    k
}

#[test]
fn a_client_gets_the_current_record_although_nothing_is_published_any_more() {
    let _watchdog = support::Watchdog::new("clock feed clients", Duration::from_secs(40));
    let run = RunId::generate().unwrap();
    let words = Arc::<ClockWords>::default();
    let feed = ClockFeed::start(&run, words.clone()).unwrap();
    let mut publisher = ClockPublisher::new(&words);
    let mut first = Client::connect(&run);
    publish(&mut publisher, &feed);
    assert_eq!(first.next(), Some(1));
    drop(first);
    let mut second = Client::connect(&run);
    assert_eq!(second.next(), Some(1));
    publish(&mut publisher, &feed);
    assert_eq!(second.next(), Some(2));
}
#[test]
fn a_client_that_comes_during_a_publication_gets_that_record_first() {
    let _watchdog = support::Watchdog::new("clock client in between", Duration::from_secs(40));
    let run = RunId::generate().unwrap();
    let words = Arc::<ClockWords>::default();
    let feed = ClockFeed::start(&run, words.clone()).unwrap();
    let mut publisher = ClockPublisher::new(&words);
    publish(&mut publisher, &feed);
    let mut first = Client::connect(&run);
    assert_eq!(first.next(), Some(1));
    drop(first);
    let half = publisher.prepare(&pattern::record(2));
    half.store_begin();
    let mut second = Client::connect(&run);
    // Time for the feed to send what it should not. Nothing good can be read now, so nothing may come.
    let moment = Some(Instant::now() + Duration::from_millis(200));
    let early = second.input.read(&mut [0; 1024], moment);
    assert_eq!(early.map_err(|e| e.kind()), Err(ErrorKind::TimedOut));
    half.store_range(0..32);
    half.store_end();
    feed.changed();
    assert_eq!(second.next(), Some(2));
}
#[test]
fn a_slow_client_gets_the_newest_record_and_no_queue() {
    let _watchdog = support::Watchdog::new("slow clock client", Duration::from_secs(40));
    let run = RunId::generate().unwrap();
    let words = Arc::<ClockWords>::default();
    let feed = ClockFeed::start(&run, words.clone()).unwrap();
    let mut publisher = ClockPublisher::new(&words);
    let mut client = Client::connect(&run);
    publish(&mut publisher, &feed);
    assert_eq!(client.next(), Some(1));
    // This thread publishes and reads. If a publication waited for the client, the feed would drop it.
    for _ in 0..50 {
        publish(&mut publisher, &feed);
        thread::sleep(Duration::from_millis(1));
    }
    let mut records = Vec::new();
    while records.last() != Some(&51) {
        records.push(client.next().expect("the feed dropped a slow client"));
    }
    assert!(records.len() <= 2, "a queue: {records:?}");
}
#[test]
fn a_client_that_does_not_read_loses_its_place_to_the_next_one() {
    let _watchdog = support::Watchdog::new("clock client without reads", Duration::from_secs(40));
    let run = RunId::generate().unwrap();
    let words = Arc::<ClockWords>::default();
    let feed = ClockFeed::start(&run, words.clone()).unwrap();
    let mut publisher = ClockPublisher::new(&words);
    publish(&mut publisher, &feed);
    let started = Instant::now();
    let mut idle = Client::connect(&run);
    // After one byte the feed is in the write of this record.
    assert!(idle.take(1));
    let mut next = Client::connect(&run);
    assert_eq!(next.next(), Some(1));
    // The limit is one second. The other two are for a loaded machine.
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(idle.next(), None);
}
#[test]
fn a_client_that_sends_anything_is_dropped() {
    let _watchdog = support::Watchdog::new("clock client that sends", Duration::from_secs(40));
    let run = RunId::generate().unwrap();
    let words = Arc::<ClockWords>::default();
    let feed = ClockFeed::start(&run, words.clone()).unwrap();
    let mut publisher = ClockPublisher::new(&words);
    publish(&mut publisher, &feed);
    let mut client = Client::connect(&run);
    assert_eq!(client.next(), Some(1));
    client.output.write_all(b"x", soon()).unwrap();
    assert_eq!(client.next(), None);
}
#[test]
fn a_dropped_feed_waits_for_no_client_and_frees_the_name() {
    let _watchdog = support::Watchdog::new("end of a clock feed", Duration::from_secs(40));
    let run = RunId::generate().unwrap();
    let words = Arc::<ClockWords>::default();
    let feed = ClockFeed::start(&run, words.clone()).unwrap();
    let mut publisher = ClockPublisher::new(&words);
    publish(&mut publisher, &feed);
    let mut client = Client::connect(&run);
    let connected = Instant::now();
    assert!(client.take(1));
    drop(feed);
    // The write began after the connect, so its limit of a second cannot have passed yet.
    assert!(connected.elapsed() < Duration::from_secs(1));
    assert_eq!(client.next(), None);
    let feed = ClockFeed::start(&run, words.clone()).unwrap();
    publish(&mut publisher, &feed);
    assert_eq!(Client::connect(&run).next(), Some(2));
}
#[test]
fn numbers_only_go_up_and_the_last_record_arrives() {
    let _watchdog = support::Watchdog::new("clock feed stress", Duration::from_secs(40));
    let run = RunId::generate().unwrap();
    let words = Arc::<ClockWords>::default();
    let feed = ClockFeed::start(&run, words.clone()).unwrap();
    let mut client = Client::connect(&run);
    let running = AtomicBool::new(true);
    let started = Instant::now();
    let (mut records, mut last) = (0, 0);
    let published = thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut publisher = ClockPublisher::new(&words);
            // The time ends it when the reader has failed.
            while running.load(Ordering::Relaxed) && started.elapsed() < Duration::from_secs(5) {
                publish(&mut publisher, &feed);
            }
            publisher.sequence()
        });
        while started.elapsed() < Duration::from_secs(2) {
            let number = client.next().unwrap();
            assert!(number > last, "{number} after {last}");
            (records, last) = (records + 1, number);
        }
        running.store(false, Ordering::Relaxed);
        writer.join().unwrap()
    });
    while last != published {
        let number = client.next().unwrap();
        assert!(number > last, "{number} after {last}");
        (records, last) = (records + 1, number);
    }
    println!("clock feed: published={published} received={records}");
    assert!(records > 100);
}
