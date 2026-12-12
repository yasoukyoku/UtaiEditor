// SPDX-License-Identifier: MIT OR Apache-2.0
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
/// The read half of a transport. A read returns the bytes that are there, Ok(0) at the end of
/// the stream, `TimedOut` when its deadline passes first and `Interrupted` once the transport
/// is closed. Read operations keep completed bytes even when cancellation races with completion.
pub trait DeadlineRead: Send {
    fn read(&mut self, out: &mut [u8], deadline: Option<Instant>) -> io::Result<usize>;
}
/// The write half of a transport. Each call writes an entire frame. A call that fails, whatever
/// the error, may have left part of the frame in the stream: the caller writes nothing more and
/// closes the transport through its [`Close`] signal. `BrokenPipe` means that the peer has
/// closed; its last bytes may still be readable. The write never closes the transport itself,
/// so that the caller can record why the stream ends before that close releases a blocked read.
pub trait DeadlineWrite: Send {
    fn write_all(&mut self, bytes: &[u8], deadline: Option<Instant>) -> io::Result<()>;
}
/// Ends the transport: blocked and later reads and writes return `Interrupted`. Callable from any
/// thread and more than once. It neither waits for the peer nor discards bytes whose write has
/// completed.
pub trait Close: Send + Sync {
    fn close(&self);
}
pub struct TransportParts {
    pub reader: Box<dyn DeadlineRead>,
    pub writer: Box<dyn DeadlineWrite>,
    pub closer: Arc<dyn Close>,
    pub peer_process_id: Option<u32>,
    pub created_at: Instant,
}
/// A duplex connection with independently cancellable reads and writes.
pub trait Transport: Send + 'static {
    fn into_parts(self) -> TransportParts;
}
struct Buffer {
    bytes: VecDeque<u8>,
    writer_open: bool,
    reader_open: bool,
}
struct Direction {
    buffer: Mutex<Buffer>,
    changed: Condvar,
    capacity: usize,
}
impl Direction {
    fn new(capacity: usize) -> Arc<Self> {
        Arc::new(Self {
            buffer: Mutex::new(Buffer {
                bytes: VecDeque::new(),
                writer_open: true,
                reader_open: true,
            }),
            changed: Condvar::new(),
            capacity,
        })
    }
}
struct Signal {
    closed: AtomicBool,
    incoming: Weak<Direction>,
    outgoing: Weak<Direction>,
}
impl Close for Signal {
    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        for direction in [&self.incoming, &self.outgoing]
            .into_iter()
            .filter_map(Weak::upgrade)
        {
            let _buffer = direction.buffer.lock().unwrap();
            direction.changed.notify_all();
        }
    }
}
impl Signal {
    fn check(&self) -> io::Result<()> {
        if self.closed.load(Ordering::Acquire) {
            Err(io::ErrorKind::Interrupted.into())
        } else {
            Ok(())
        }
    }
}
struct MemoryState {
    incoming: Arc<Direction>,
    outgoing: Arc<Direction>,
    signal: Arc<Signal>,
}
impl Drop for MemoryState {
    fn drop(&mut self) {
        self.incoming.buffer.lock().unwrap().reader_open = false;
        self.outgoing.buffer.lock().unwrap().writer_open = false;
        self.incoming.changed.notify_all();
        self.outgoing.changed.notify_all();
    }
}
#[derive(Clone)]
pub struct MemoryCloser(Arc<Signal>);
impl MemoryCloser {
    pub fn close(&self) {
        self.0.close();
    }
}
impl Close for MemoryCloser {
    fn close(&self) {
        self.close();
    }
}
pub struct MemoryReader(Arc<MemoryState>);
pub struct MemoryWriter(Arc<MemoryState>);
pub struct MemoryTransport {
    state: Arc<MemoryState>,
    created_at: Instant,
}
impl MemoryTransport {
    pub fn pair() -> (Self, Self) {
        Self::pair_with_capacity(65536)
    }
    pub fn pair_with_capacity(capacity: usize) -> (Self, Self) {
        assert!(capacity > 0, "memory transport capacity must be positive");
        let a = Direction::new(capacity);
        let b = Direction::new(capacity);
        let created_at = Instant::now();
        let make = |incoming: Arc<Direction>, outgoing: Arc<Direction>| Self {
            state: Arc::new(MemoryState {
                signal: Arc::new(Signal {
                    closed: AtomicBool::new(false),
                    incoming: Arc::downgrade(&incoming),
                    outgoing: Arc::downgrade(&outgoing),
                }),
                incoming,
                outgoing,
            }),
            created_at,
        };
        (make(a.clone(), b.clone()), make(b, a))
    }
    pub fn closer(&self) -> MemoryCloser {
        MemoryCloser(self.state.signal.clone())
    }
    pub fn split(self) -> (MemoryReader, MemoryWriter, MemoryCloser) {
        let closer = self.closer();
        (
            MemoryReader(self.state.clone()),
            MemoryWriter(self.state),
            closer,
        )
    }
    /// Half-close only the write direction, preserving buffered bytes for the peer.
    pub fn close_write(&mut self) {
        self.state.outgoing.buffer.lock().unwrap().writer_open = false;
        self.state.outgoing.changed.notify_all();
    }
}
impl DeadlineRead for MemoryReader {
    fn read(&mut self, out: &mut [u8], deadline: Option<Instant>) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        self.0.signal.check()?;
        let direction = &self.0.incoming;
        let mut buffer = direction.buffer.lock().unwrap();
        loop {
            if !buffer.bytes.is_empty() {
                let count = out.len().min(buffer.bytes.len());
                for byte in &mut out[..count] {
                    *byte = buffer.bytes.pop_front().unwrap();
                }
                direction.changed.notify_all();
                return Ok(count);
            }
            if !buffer.writer_open {
                return Ok(0);
            }
            self.0.signal.check()?;
            buffer = match deadline {
                Some(limit) => {
                    if Instant::now() >= limit {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    direction
                        .changed
                        .wait_timeout(buffer, limit.saturating_duration_since(Instant::now()))
                        .unwrap()
                        .0
                }
                None => direction.changed.wait(buffer).unwrap(),
            };
        }
    }
}
impl DeadlineWrite for MemoryWriter {
    fn write_all(&mut self, mut bytes: &[u8], deadline: Option<Instant>) -> io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.0.signal.check()?;
        let direction = &self.0.outgoing;
        let mut buffer = direction.buffer.lock().unwrap();
        while !bytes.is_empty() {
            if !buffer.reader_open || !buffer.writer_open {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.0.signal.check()?;
            let count = bytes.len().min(direction.capacity - buffer.bytes.len());
            if count > 0 {
                buffer.bytes.extend(&bytes[..count]);
                bytes = &bytes[count..];
                direction.changed.notify_all();
                continue;
            }
            buffer = match deadline {
                Some(limit) => {
                    if Instant::now() >= limit {
                        // The taken part stays readable; the caller closes the transport.
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    direction
                        .changed
                        .wait_timeout(buffer, limit.saturating_duration_since(Instant::now()))
                        .unwrap()
                        .0
                }
                None => direction.changed.wait(buffer).unwrap(),
            };
        }
        Ok(())
    }
}
/// Blocking reads without a deadline. A peer's end of stream reads as `Ok(0)`.
/// After the local closer has run, every read fails with `ConnectionAborted`
/// instead of the `Interrupted` of [`DeadlineRead`]: std treats `Interrupted` as
/// "try again", so `read_exact` and `read_to_end` would retry a closed transport
/// for ever. `ConnectionAborted` names a connection ended on this side and stays
/// distinct from the `BrokenPipe` of a peer that went away.
impl Read for MemoryTransport {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        MemoryReader(self.state.clone())
            .read(out, None)
            .map_err(|error| match error.kind() {
                io::ErrorKind::Interrupted => io::ErrorKind::ConnectionAborted.into(),
                _ => error,
            })
    }
}
/// Blocking writes without a deadline. A call takes as many bytes as there is room for, at least
/// one, and waits only while there is none; std's `write_all` takes the rest. A call that fails
/// has taken nothing, as std requires. After the peer has gone or the write direction was
/// half-closed, writes fail with `BrokenPipe`; after the local closer has run they fail with
/// `ConnectionAborted`, for the reason given at the `Read` implementation, so `write_all` returns.
impl Write for MemoryTransport {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let aborted = |_| io::Error::from(io::ErrorKind::ConnectionAborted);
        self.state.signal.check().map_err(aborted)?;
        let direction = &self.state.outgoing;
        let mut buffer = direction.buffer.lock().unwrap();
        loop {
            if !buffer.reader_open || !buffer.writer_open {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.state.signal.check().map_err(aborted)?;
            let count = bytes.len().min(direction.capacity - buffer.bytes.len());
            if count > 0 {
                buffer.bytes.extend(&bytes[..count]);
                direction.changed.notify_all();
                return Ok(count);
            }
            buffer = direction.changed.wait(buffer).unwrap();
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Transport for MemoryTransport {
    fn into_parts(self) -> TransportParts {
        let created_at = self.created_at;
        let (reader, writer, closer) = self.split();
        TransportParts {
            reader: Box::new(reader),
            writer: Box::new(writer),
            closer: Arc::new(closer),
            peer_process_id: None,
            created_at,
        }
    }
}
// SPDX-License-Identifier: MIT OR Apache-2.0
impl Transport for TransportParts {
    fn into_parts(self) -> Self {
        self
    }
}
