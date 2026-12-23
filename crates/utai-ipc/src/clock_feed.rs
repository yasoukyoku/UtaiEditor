// SPDX-License-Identifier: MIT OR Apache-2.0
//! The clock record on its way to the shell's main process, over the pipe of [`PipeSuffix::AudioClock`].
use crate::{
    connection_failed,
    framing::Frame,
    names::RunId,
    pipe::{PipeCloser, PipeListener, PipeName, PipeStream, PipeSuffix},
    shared_clock::{ClockReader, ClockWords},
    transport::{DeadlineRead, DeadlineWrite},
};
use std::{
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use utai_protocol::types::ErrorObject;

/// A client that takes longer to read a record is dropped.
const WRITE_LIMIT: Duration = Duration::from_secs(1);
/// The pause after an accept that failed. A publication may cut it short, and dropping the feed may
/// wait for it.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// Sends the newest record of the words to one client at a time, each as one binary frame.
///
/// A client gets the newest good record as soon as it is accepted, also when nothing is published
/// any more, and then the newest one after each [`changed`](Self::changed). One that comes during a
/// publication waits for the end of it. The numbers that a client gets only go up.
/// The pipe has no buffer, so a slow client finds one record that waited for it and then the
/// newest, never a queue. A client that leaves, sends anything or does not read a record within a
/// second is dropped, and the next one gets its place.
///
/// Dropping the feed ends its thread and frees the name of the pipe without waiting for a client.
pub struct ClockFeed {
    state: Arc<Mutex<State>>,
    listener: PipeCloser,
    thread: Option<JoinHandle<()>>,
}
#[derive(Default)]
struct State {
    stopped: bool,
    client: Option<PipeCloser>,
}

impl ClockFeed {
    /// Create the pipe of the run and start to serve it. The one publisher of the words writes
    /// them through a [`ClockPublisher`](crate::ClockPublisher) of its own.
    pub fn start(run: &RunId, words: Arc<ClockWords>) -> Result<Self, ErrorObject> {
        let name = PipeName::new(run, PipeSuffix::AudioClock);
        let pipe = PipeListener::with_buffers(name, "audio", Some("shell"), 0)?;
        let listener = pipe.closer();
        let state = Arc::<Mutex<State>>::default();
        let served = state.clone();
        let thread = thread::Builder::new()
            .name("clock feed".into())
            .spawn(move || serve(&served, pipe, &words))
            .map_err(|e| {
                connection_failed(
                    "shell",
                    e.raw_os_error().unwrap_or(0) as u32,
                    "start clock feed thread",
                )
            })?;
        Ok(Self {
            state,
            listener,
            thread: Some(thread),
        })
    }
    /// Say that a record was published. Call it on the publisher's thread after each publication,
    /// never in the device callback (ADR-0008 item 18). It wakes the feed's thread and waits for
    /// nothing, whatever the client does.
    pub fn changed(&self) {
        if let Some(thread) = &self.thread {
            thread.thread().unpark();
        }
    }
}
impl Drop for ClockFeed {
    fn drop(&mut self) {
        let mut state = lock(&self.state);
        state.stopped = true;
        if let Some(client) = &state.client {
            client.close();
        }
        drop(state);
        self.listener.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}
fn serve(state: &Mutex<State>, mut pipe: PipeListener, words: &ClockWords) {
    loop {
        let accepted = pipe.accept(None);
        let mut state = lock(state);
        if state.stopped {
            return;
        }
        if let Ok(Some(client)) = accepted {
            state.client = Some(client.closer());
            drop(state);
            send(client, words);
        } else {
            drop(state);
            thread::park_timeout(ACCEPT_PAUSE);
        }
    }
}
/// Send to this client until it leaves or is dropped.
///
/// The token of `park` is the event that both `changed` and the end of the client set. It stays set
/// while this thread is busy, so none of them is missed: nothing else in the loop parks. The end of
/// the scope takes tokens too, but then the next client gets the newest record without one.
fn send(client: PipeStream, words: &ClockWords) {
    let (mut input, mut output, closer) = client.split();
    // It keeps the last good record, which must not be one from the time of an earlier client.
    let mut reader = ClockReader::new(words);
    let feed = thread::current();
    let ended = AtomicBool::new(false);
    thread::scope(|scope| {
        // The read ends when the client leaves, when it sends anything and when `closer` closes.
        let watch = thread::Builder::new()
            .name("clock feed client".into())
            .spawn_scoped(scope, || {
                let _ = input.read(&mut [0], None);
                ended.store(true, Ordering::Release);
                feed.unpark();
            });
        let mut sent = None;
        while watch.is_ok() && !ended.load(Ordering::Acquire) {
            // A read that met a publication gives nothing new; that publication wakes us.
            if let Some(record) = reader.read().filter(|r| sent != Some(r.seq_begin)) {
                sent = Some(record.seq_begin);
                let frame = Frame::Clock(record.encode()).encode();
                let limit = Instant::now() + WRITE_LIMIT;
                if output.write_all(&frame, Some(limit)).is_err() {
                    break;
                }
            }
            thread::park();
        }
        closer.close();
    });
}
