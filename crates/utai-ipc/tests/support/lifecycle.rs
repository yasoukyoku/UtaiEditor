// SPDX-License-Identifier: MIT OR Apache-2.0
//! Helpers for the lifecycle tests: bounded waits that turn a hang or a panic into a test failure,
//! transport pairs, and transport halves that panic.
use std::{
    io,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    transport::{DeadlineRead, DeadlineWrite, Transport, TransportParts},
    *,
};

/// The limit of a wait that only a hang reaches.
pub const HANG: Duration = Duration::from_secs(60);
/// The limit of a whole test, which waits several times.
pub const TEST_HANG: Duration = HANG.saturating_mul(4);

pub type Pair = fn() -> (TransportParts, TransportParts);
pub fn memory() -> (TransportParts, TransportParts) {
    let (a, b) = MemoryTransport::pair();
    (a.into_parts(), b.into_parts())
}
#[cfg(windows)]
pub fn pipe() -> (TransportParts, TransportParts) {
    use utai_ipc::pipe::*;
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let a = connect(&name, "test", Some("guardian"), None).unwrap();
    let b = listener.accept(None).unwrap().unwrap();
    (a.into_parts(), b.into_parts())
}
pub fn pairs() -> Vec<(&'static str, Pair)> {
    let pairs: Vec<(&'static str, Pair)> = vec![("memory", memory)];
    #[cfg(windows)]
    let pairs = {
        let mut pairs = pairs;
        pairs.push(("pipe", pipe));
        pairs
    };
    pairs
}
fn panic_text(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|text| text.to_string()))
        .unwrap_or_default()
}
/// A call running on a thread of its own.
pub struct Pending<T>(mpsc::Receiver<Result<T, String>>);
impl<T> Pending<T> {
    /// None when the call has not returned within the limit, Err with its message when it panicked.
    pub fn wait(&self, limit: Duration) -> Option<Result<T, String>> {
        self.0.recv_timeout(limit).ok()
    }
}
pub fn spawn<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> Pending<T> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(call));
        let _ = tx.send(result.map_err(panic_text));
    });
    Pending(rx)
}
pub fn within<T: Send + 'static>(
    limit: Duration,
    call: impl FnOnce() -> T + Send + 'static,
) -> Option<Result<T, String>> {
    spawn(call).wait(limit)
}
/// Every event up to the final one; None for the final event when it did not come within the limit.
pub fn events_until_end(
    connection: &Connection,
    limit: Duration,
) -> (Vec<ConnectionEvent>, Option<EndReason>) {
    let deadline = Instant::now() + limit;
    let mut events = Vec::new();
    loop {
        match connection.next_event(Some(deadline)) {
            Some(ConnectionEvent::Ended(reason)) => {
                assert!(connection.next_event(Some(Instant::now())).is_none());
                return (events, Some(reason));
            }
            Some(event) => events.push(event),
            None => return (events, None),
        }
    }
}
pub fn describe(reason: &EndReason) -> String {
    match reason.error() {
        Some(error) => {
            let variant = format!("{reason:?}");
            let variant = variant.split('(').next().unwrap_or_default().to_string();
            match error.params.get("timeout_ms") {
                Some(limit) => format!("{variant} {} {limit}", error.code),
                None => format!("{variant} {} [{}]", error.code, error.english_detail),
            }
        }
        None => format!("{reason:?}"),
    }
}
/// A read half that panics on its first call.
pub struct PanicRead;
impl DeadlineRead for PanicRead {
    fn read(&mut self, _: &mut [u8], _: Option<Instant>) -> io::Result<usize> {
        panic!("test transport read failed")
    }
}
/// A write half that panics on its first call.
pub struct PanicWrite;
impl DeadlineWrite for PanicWrite {
    fn write_all(&mut self, _: &[u8], _: Option<Instant>) -> io::Result<()> {
        panic!("test transport write failed")
    }
}
