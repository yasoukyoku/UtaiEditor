// SPDX-License-Identifier: GPL-3.0-or-later
//! The clock record on its way from audio to the pages (ADR-0003 item 7b). A thread takes the records from audio's pipe
//! and copies each into a buffer that all windows of an engine share. The main thread makes that buffer and gives it to
//! each new page; it does nothing else for the clock.
#[cfg(feature = "diag")]
pub mod diag;
use crate::link::{Timing, backoff, permanent};
use crate::{SHELL, hop, log, relay, views};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use utai_ipc::pipe::{self, PipeName, PipeStream, PipeSuffix};
use utai_ipc::shared_clock::ClockWords;
use utai_ipc::transport::DeadlineRead;
use utai_ipc::{
    ClockPublisher, Decoder, Frame, FramingError, RunId, connection_failed, malformed, peer_gone,
};
use utai_log::Level;
use utai_protocol::clock::{ClockRecord, RECORD_BYTES, SEQ_END_OFFSET};
use utai_protocol::types::ErrorObject;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{Error, Interface, w};

/// What audio is called in errors.
const AUDIO: &str = "audio";

/// Where the records go. The lock is held for one copy at most, and never across a call to the engine.
static SLOT: Mutex<Slot> = Mutex::new(Slot::new());
/// `stop` was called.
static IS_OVER: AtomicBool = AtomicBool::new(false);
fn slot() -> MutexGuard<'static, Slot> {
    SLOT.lock().unwrap_or_else(|e| e.into_inner())
}
struct Slot {
    /// The newest record of the audio that is connected, also while there is no buffer.
    last: Option<ClockRecord>,
    /// The record in the buffer of an engine, and the number of that engine.
    target: Option<(u32, ClockPublisher<'static>)>,
    /// The number of the last record that a buffer got. The shell counts for itself and goes on in the next buffer,
    /// because the numbers of an epoch may not begin again.
    number: u32,
}
impl Slot {
    const fn new() -> Self {
        Self {
            last: None,
            target: None,
            number: 0,
        }
    }
    fn take(&mut self, record: ClockRecord) {
        if let Some((_, publisher)) = &mut self.target {
            self.number = publisher.publish(&record);
        }
        self.last = Some(record);
    }
    /// Audio is gone. The record in the buffer becomes one whose writing never ends: a page keeps the record that it has
    /// read and sees it grow old, and a new page has none.
    fn forget(&mut self) {
        if let (Some(last), Some((_, publisher))) = (self.last.take(), &mut self.target) {
            publisher.prepare(&last).store_begin();
        }
    }
    /// The records go here from now on, beginning with the last one, which may be the only one for long.
    fn aim(&mut self, engine: u32, words: &'static ClockWords) {
        words[SEQ_END_OFFSET / 4].store(self.number, Ordering::Relaxed);
        let mut publisher = ClockPublisher::new(words);
        if let Some(last) = &self.last {
            self.number = publisher.publish(last);
        }
        self.target = Some((engine, publisher));
    }
    /// Nothing is written to the buffer of this engine any more. The next engine may have its buffer already, because
    /// every window tells of the loss.
    fn lose(&mut self, engine: u32) {
        self.target.take_if(|(of, _)| *of == engine);
    }
}

thread_local! {
    /// The buffer of the newest engine. It is let go only when the next one has taken its place in SLOT.
    static BUFFER: RefCell<Option<(u32, ICoreWebView2SharedBuffer)>> = const { RefCell::new(None) };
}
/// The call that failed, and how.
type Failed = (&'static str, Error);

/// Gives the buffer of its engine, for reading only, to a page that has just sent its first message.
pub fn post(label: &str, webview: &ICoreWebView2) {
    let engine = views::engine_of(label);
    let posted = buffer(engine, webview).and_then(|buffer| {
        let access = COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY;
        // SAFETY: a live webview and buffer of this thread and a null-terminated string; the call queues the event.
        unsafe {
            webview.cast::<ICoreWebView2_17>().and_then(|w| {
                w.PostSharedBufferToScript(&buffer, access, w!(r#"{"utai":"clock"}"#))
            })
        }
        .map_err(|e| ("PostSharedBufferToScript", e))
    });
    match posted {
        Ok(()) => log::event("clock.posted", json!({"view": label, "engine": engine})),
        Err((call, error)) => {
            let hresult = format!("{:#010X}", error.code().0);
            let fields = json!({"view": label, "call": call, "hresult": hresult});
            log::event("clock.bufferFailed", fields);
        }
    }
}
/// The buffer of this engine, which is made for its first page. It has room for a second record in a build with the
/// diagnostic methods: a writer of a test keeps that one itself.
fn buffer(engine: u32, webview: &ICoreWebView2) -> Result<ICoreWebView2SharedBuffer, Failed> {
    let made = BUFFER.with_borrow(|made| {
        let (of, buffer) = made.as_ref()?;
        (*of == engine).then(|| buffer.clone())
    });
    if let Some(buffer) = made {
        return Ok(buffer);
    }
    let size = RECORD_BYTES * if hop::diagnostics() { 2 } else { 1 };
    let mut start = std::ptr::null_mut();
    // SAFETY: calls on the main thread with a live webview and a valid out pointer.
    let buffer = unsafe {
        let buffer = webview
            .cast::<ICoreWebView2_2>()
            .and_then(|webview| webview.Environment()?.cast::<ICoreWebView2Environment12>())
            .and_then(|environment| environment.CreateSharedBuffer(size as u64))
            .map_err(|e| ("CreateSharedBuffer", e))?;
        buffer.Buffer(&mut start).map_err(|e| ("Buffer", e))?;
        buffer
    };
    // SAFETY: the start of a mapped section of at least the size of a record, which only atomic operations write. It is
    // there as long as BUFFER has the buffer, and that has it until SLOT has the words of the next one.
    let words = unsafe { &*start.cast::<ClockWords>() };
    slot().aim(engine, words);
    log::event("clock.buffer", json!({"engine": engine, "size": size}));
    drop(BUFFER.replace(Some((engine, buffer.clone()))));
    Ok(buffer)
}
/// The browser process of this window's engine has ended. The records wait for the buffer of the next one.
pub fn engine_lost(label: &str) {
    slot().lose(views::engine_of(label));
}

/// Starts the thread that takes the records of this run. Nobody waits for it: it ends with the process.
pub fn start(run: &RunId) {
    let host = Audio {
        name: PipeName::new(run, PipeSuffix::AudioClock),
        copied: Copied::default(),
    };
    let mut link = Link::new(host);
    let thread = std::thread::Builder::new().name("clock-link".into());
    let started = thread.spawn(move || {
        loop {
            std::thread::sleep(link.turn());
        }
    });
    if let Err(error) = started {
        let number = error.raw_os_error().unwrap_or(0) as u32;
        let cause = connection_failed(AUDIO, number, "the thread of the clock did not start");
        log::event_at("clock.unreachable", Level::Error, json!({"cause": cause}));
    }
}

/// The user ends the program. Audio goes before this process does, and the log is not to call that a loss.
pub fn stop() {
    IS_OVER.store(true, Ordering::Relaxed);
}

/// What the link needs of the shell; a test has its own.
trait Host {
    fn connect(&mut self) -> Result<PipeStream, ErrorObject>;
    fn take(&mut self, record: ClockRecord);
    /// The process that serves the pipe, once a connection has brought a record.
    #[cfg(feature = "diag")]
    fn writer(&mut self, pid: u32);
    /// A connection that brought records has ended.
    fn gone(&mut self);
    fn log(&mut self, name: &str, fields: Value);
}
struct Audio {
    name: PipeName,
    copied: Copied,
}
impl Host for Audio {
    fn connect(&mut self) -> Result<PipeStream, ErrorObject> {
        /// How long a busy pipe is waited for; a missing one fails at once.
        const BUSY: Duration = Duration::from_millis(250);
        pipe::connect(&self.name, SHELL, Some(AUDIO), Some(Instant::now() + BUSY))
    }
    fn take(&mut self, record: ClockRecord) {
        let anchor = record.anchor_qpc;
        slot().take(record);
        #[cfg(feature = "diag")]
        diag::changed();
        if hop::diagnostics() {
            let now = relay::qpc();
            let micros = (now.qpc as f64 - anchor as f64) / now.qpc_frequency as f64 * 1e6;
            if let Some(fields) = self.copied.add(micros as i64, Instant::now()) {
                log::event("clock.copied", fields);
            }
        }
    }
    #[cfg(feature = "diag")]
    fn writer(&mut self, pid: u32) {
        diag::writer(Some(pid));
    }
    fn gone(&mut self) {
        slot().forget();
        #[cfg(feature = "diag")]
        diag::writer(None);
    }
    fn log(&mut self, name: &str, fields: Value) {
        if !IS_OVER.load(Ordering::Relaxed) {
            log::event(name, fields);
        }
    }
}

/// The connection to audio's pipe and the way back to it after a loss.
struct Link<H> {
    host: H,
    timing: Timing,
    failures: usize,
    /// Since the last connection that brought a record.
    attempts: u64,
    /// The causes that the log has since then, by code and system number. Until audio serves the pipe the thread tries
    /// again and again, and must neither fill the log nor remember more and more.
    reported: HashSet<String>,
}
impl<H: Host> Link<H> {
    fn new(host: H) -> Self {
        Self {
            host,
            timing: Timing::default(),
            failures: 0,
            attempts: 0,
            reported: HashSet::new(),
        }
    }

    /// Makes one attempt and, if it brings a connection, takes its records until it ends. Returns the pause before the
    /// next one. The connection counts from its first good record on: another client may have the only place on the pipe,
    /// and audio may have nothing to say yet.
    fn turn(&mut self) -> Duration {
        self.attempts += 1;
        let stream = match self.host.connect() {
            Ok(stream) => stream,
            Err(error) => return self.failed(error),
        };
        let server = stream.peer_process_id();
        // The shell never writes: audio drops a client that does.
        let (mut input, ..) = stream.split();
        let mut decoder = Decoder::new(RECORD_BYTES, AUDIO);
        let mut chunk = [0; 1024];
        let (mut records, mut frame_errors, mut since) = (0_u64, 0_u64, Instant::now());
        let end = loop {
            let size = match input.read(&mut chunk, None) {
                Ok(0) => break peer_gone(AUDIO, "the pipe ended without a clock record"),
                Ok(size) => size,
                Err(error) => {
                    let number = pipe::os_error(&error).unwrap_or(0) as u32;
                    break connection_failed(AUDIO, number, "the clock pipe could not be read");
                }
            };
            for frame in decoder.feed(&chunk[..size]) {
                match record(frame) {
                    Ok(record) => {
                        self.host.take(record);
                        records += 1;
                        if records == 1 {
                            #[cfg(feature = "diag")]
                            self.host.writer(server);
                            since = Instant::now();
                            let fields = json!({"attempts": self.attempts, "serverPid": server});
                            self.host.log("clock.connected", fields);
                        }
                    }
                    Err(error) => {
                        frame_errors += 1;
                        if records == 0 {
                            self.report(error);
                        }
                    }
                }
            }
            if decoder.is_fatal() {
                break malformed(AUDIO, "the clock pipe cannot be read any further");
            }
        };
        if records == 0 {
            return self.failed(end);
        }
        self.host.gone();
        let fields = json!({"records": records, "frameErrors": frame_errors});
        self.host.log("clock.lost", fields);
        self.attempts = 0;
        self.reported.clear();
        self.pause(false, Some(since.elapsed()))
    }
    fn failed(&mut self, error: ErrorObject) -> Duration {
        let permanent = permanent(&error);
        self.report(error);
        self.pause(permanent, None)
    }
    fn pause(&mut self, permanent: bool, stayed_up: Option<Duration>) -> Duration {
        let pause;
        (pause, self.failures) = backoff(&self.timing, self.failures, permanent, stayed_up);
        pause
    }
    fn report(&mut self, cause: ErrorObject) {
        let key = format!("{} {:?}", cause.code, cause.params.get("os_error"));
        if self.reported.insert(key) {
            self.host.log("clock.unreachable", json!({"cause": cause}));
        }
    }
}
fn record(frame: Result<Frame, FramingError>) -> Result<ClockRecord, ErrorObject> {
    match frame {
        Ok(Frame::Clock(bytes)) => ClockRecord::decode(&bytes)
            .map_err(|e| malformed(AUDIO, format!("invalid clock record: {e:?}"))),
        Ok(Frame::Json(_)) => Err(malformed(AUDIO, "a JSON message on the clock pipe")),
        Err(error) => Err(error.error),
    }
}

/// How long the records took from the moment they speak of to the copy, for a test.
#[derive(Default)]
struct Copied {
    since: Option<Instant>,
    count: u64,
    max: i64,
    micros: Vec<i64>,
}
impl Copied {
    const PERIOD: Duration = Duration::from_secs(10);
    /// The percentiles come from the first records of a period, this many at most. Audio sends about a thousand.
    const KEPT: usize = 4096;
    /// Gives the values of the period that this record ends.
    fn add(&mut self, micros: i64, now: Instant) -> Option<Value> {
        let since = *self.since.get_or_insert(now);
        self.count += 1;
        self.max = self.max.max(micros);
        if self.micros.len() < Self::KEPT {
            self.micros.push(micros);
        }
        if now.duration_since(since) < Self::PERIOD {
            return None;
        }
        self.micros.sort_unstable();
        let rank = |percent: usize| self.micros[(self.micros.len() * percent).div_ceil(100) - 1];
        let (p50, p95) = (rank(50), rank(95));
        let fields = json!({"count": self.count, "p50Us": p50, "p95Us": p95, "maxUs": self.max});
        *self = Self::default();
        Some(fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use utai_ipc::pipe::PipeListener;
    use utai_ipc::transport::DeadlineWrite;
    use utai_ipc::{ClockReader, clock_pattern, timeout};

    fn words() -> &'static ClockWords {
        Box::leak(Box::default())
    }
    /// The number and the epoch of the record that a page sees.
    fn seen(words: &ClockWords) -> Option<(u32, u32)> {
        let record = ClockReader::new(words).attempt().ok()?;
        Some((record.seq_begin, record.epoch))
    }

    #[test]
    fn a_new_buffer_begins_with_the_last_record_and_the_numbers_go_on() {
        let mut slot = Slot::new();
        let (first, second) = (words(), words());
        slot.aim(1, first);
        assert_eq!(seen(first), None);
        for epoch in [70, 71] {
            slot.take(clock_pattern::record(epoch));
        }
        assert_eq!(seen(first), Some((2, 71)));
        slot.aim(2, second);
        assert_eq!(seen(second), Some((3, 71)));
        slot.take(clock_pattern::record(72));
        assert_eq!((seen(first), seen(second)), (Some((2, 71)), Some((4, 72))));
    }

    #[test]
    fn a_lost_engine_gets_nothing_more_and_the_next_one_the_newest_record() {
        let mut slot = Slot::new();
        // The records before the first buffer are not lost either.
        slot.take(clock_pattern::record(80));
        let (first, second) = (words(), words());
        slot.aim(1, first);
        assert_eq!(seen(first), Some((1, 80)));
        slot.lose(1);
        slot.take(clock_pattern::record(81));
        assert_eq!(seen(first), Some((1, 80)));
        slot.aim(2, second);
        assert_eq!(seen(second), Some((2, 81)));
        // The second window tells of the first engine's loss when the next engine is already there.
        slot.lose(1);
        slot.take(clock_pattern::record(82));
        assert_eq!(seen(second), Some((3, 82)));
    }

    #[test]
    fn no_page_finds_the_record_of_an_audio_that_is_gone() {
        let mut slot = Slot::new();
        let (first, second) = (words(), words());
        slot.aim(1, first);
        slot.take(clock_pattern::record(90));
        slot.forget();
        assert_eq!(seen(first), None);
        // The next audio writes on in the same buffer, under a number that no page has seen.
        slot.take(clock_pattern::record(91));
        let (number, epoch) = seen(first).unwrap();
        assert!(number > 1 && epoch == 91, "{number} {epoch}");
        slot.forget();
        // Nor is it there on the next engine.
        slot.aim(2, second);
        assert_eq!(seen(second), None);
        slot.take(clock_pattern::record(92));
        assert_eq!(seen(second).unwrap().1, 92);
        // Without a buffer there is nothing to do but to forget.
        slot.lose(2);
        slot.forget();
        assert!(slot.last.is_none());
    }

    /// Tells the test what the link does, in the order in which it does it.
    struct Told<C> {
        connect: C,
        told: mpsc::Sender<(String, Value)>,
    }
    impl<C: FnMut() -> Result<PipeStream, ErrorObject>> Host for Told<C> {
        fn connect(&mut self) -> Result<PipeStream, ErrorObject> {
            (self.connect)()
        }
        fn take(&mut self, record: ClockRecord) {
            let _ = self.told.send(("record".into(), json!(record.epoch)));
        }
        #[cfg(feature = "diag")]
        fn writer(&mut self, pid: u32) {
            let _ = self.told.send(("writer".into(), json!(pid)));
        }
        fn gone(&mut self) {
            let _ = self.told.send(("gone".into(), Value::Null));
        }
        fn log(&mut self, name: &str, fields: Value) {
            let _ = self.told.send((name.into(), fields));
        }
    }
    const LIMIT: Duration = Duration::from_secs(10);

    #[test]
    fn a_connection_counts_from_its_first_good_record_on() {
        let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::AudioClock);
        let mut listener = PipeListener::new(name.clone(), AUDIO, Some(SHELL)).unwrap();
        let (told, heard) = mpsc::channel();
        let connect =
            move || pipe::connect(&name, SHELL, Some(AUDIO), Some(Instant::now() + LIMIT));
        let mut link = Link::new(Told { connect, told });
        let (over, pauses) = mpsc::channel();
        std::thread::spawn(move || {
            // The second and the fourth connection bring records. The second stays up long enough, the fourth does not.
            for stable in [Duration::ZERO, Duration::ZERO, Duration::MAX, Duration::MAX] {
                link.timing.stable = stable;
                let _ = over.send(link.turn().as_millis());
            }
        });
        let mut accept = || {
            let client = listener.accept(Some(Instant::now() + LIMIT)).unwrap();
            client.expect("no client in time")
        };
        let next = || heard.recv_timeout(LIMIT).unwrap();
        let unreachable = |code: &str| {
            let (name, fields) = next();
            assert_eq!(
                (name.as_str(), &fields["cause"]["code"]),
                ("clock.unreachable", &json!(code))
            );
        };
        let good = |epoch| Frame::Clock(clock_pattern::record(epoch).encode()).encode();
        let by = || Some(Instant::now() + LIMIT);

        // A pipe that opened and ended says nothing about a clock.
        drop(accept());
        unreachable("IPC_PEER_GONE");
        let (_input, mut output, _) = accept().split();
        // Neither does a record with a wrong checksum, which is worth a line all the same.
        let mut wrong = good(1);
        *wrong.last_mut().unwrap() ^= 1;
        output.write_all(&wrong, by()).unwrap();
        unreachable("IPC_FRAME_MALFORMED");
        output.write_all(&good(2), by()).unwrap();
        assert_eq!(next(), ("record".into(), json!(2)));
        let pid = std::process::id();
        #[cfg(feature = "diag")]
        assert_eq!(next(), ("writer".into(), json!(pid)));
        let connected = json!({"attempts": 2, "serverPid": pid});
        assert_eq!(next(), ("clock.connected".into(), connected));
        output.write_all(&wrong, by()).unwrap();
        output.write_all(&good(3), by()).unwrap();
        assert_eq!(next(), ("record".into(), json!(3)));
        drop((_input, output));
        assert_eq!(next(), ("gone".into(), Value::Null));
        let lost = json!({"records": 2, "frameErrors": 2});
        assert_eq!(next(), ("clock.lost".into(), lost));
        // After a loss each cause is worth a line again, and the attempts count anew.
        drop(accept());
        unreachable("IPC_PEER_GONE");
        let (_input, mut output, _) = accept().split();
        output.write_all(&good(4), by()).unwrap();
        assert_eq!(next(), ("record".into(), json!(4)));
        #[cfg(feature = "diag")]
        assert_eq!(next(), ("writer".into(), json!(pid)));
        let connected = json!({"attempts": 2, "serverPid": pid});
        assert_eq!(next(), ("clock.connected".into(), connected));
        drop((_input, output));
        let pauses: Vec<_> = (0..4)
            .map(|_| pauses.recv_timeout(LIMIT).unwrap())
            .collect();
        assert_eq!(pauses, [100, 100, 250, 500]);
    }

    #[test]
    fn a_pipe_that_nobody_serves_has_one_line_for_each_cause() {
        let (told, heard) = mpsc::channel();
        let mut number = 0;
        let connect = move || {
            number += 1;
            Err(match number {
                ..=100 => connection_failed(AUDIO, 2, format!("missing {number}")),
                101 => connection_failed(AUDIO, 5, "of another owner"),
                _ if number % 2 == 0 => timeout(AUDIO, 250, "busy"),
                _ => connection_failed(AUDIO, 2, "missing"),
            })
        };
        let mut link = Link::new(Told { connect, told });
        let mut pauses: Vec<_> = (0..200).map(|_| link.turn().as_millis()).collect();
        assert_eq!(pauses.remove(100), 5000);
        assert_eq!(pauses[..4], [100, 250, 500, 1000]);
        assert!(pauses[4..].iter().all(|&pause| pause == 1000), "{pauses:?}");
        let lines: Vec<_> = heard.try_iter().collect();
        let causes = lines.iter().map(|(name, fields)| {
            let cause = &fields["cause"];
            (
                name.as_str(),
                cause["code"].as_str().unwrap(),
                &cause["params"]["os_error"],
            )
        });
        assert_eq!(
            causes.collect::<Vec<_>>(),
            [
                ("clock.unreachable", "IPC_CONNECTION_FAILED", &json!(2)),
                ("clock.unreachable", "IPC_CONNECTION_FAILED", &json!(5)),
                ("clock.unreachable", "IPC_TIMEOUT", &Value::Null),
            ]
        );
    }

    #[test]
    fn the_time_to_the_copy_is_told_once_a_period_and_kept_for_no_longer() {
        let start = Instant::now();
        let mut copied = Copied::default();
        for micros in (1..100).rev() {
            assert_eq!(copied.add(micros, start), None);
        }
        let told = copied.add(100, start + Copied::PERIOD);
        let expected = json!({"count": 100, "p50Us": 50, "p95Us": 95, "maxUs": 100});
        assert_eq!(told, Some(expected));
        // A writer without a pause sends far more than audio.
        for _ in 0..2 * Copied::KEPT {
            assert_eq!(copied.add(7, start), None);
        }
        assert_eq!(copied.micros.len(), Copied::KEPT);
        let told = copied.add(9, start + Copied::PERIOD).unwrap();
        assert_eq!((&told["count"], &told["maxUs"]), (&json!(8193), &json!(9)));
    }
}
