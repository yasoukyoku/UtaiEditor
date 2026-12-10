// SPDX-License-Identifier: MIT OR Apache-2.0
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, Sender};
/// Blocking byte stream. A named-pipe adapter implements Read, Write and Send.
pub trait Transport: Read + Write + Send {}
impl<T: Read + Write + Send> Transport for T {}
pub struct MemoryTransport {
    tx: Option<Sender<Vec<u8>>>,
    rx: Receiver<Vec<u8>>,
    buffered: VecDeque<u8>,
}
impl MemoryTransport {
    pub fn pair() -> (Self, Self) {
        let (atx, arx) = mpsc::channel();
        let (btx, brx) = mpsc::channel();
        (
            Self {
                tx: Some(atx),
                rx: brx,
                buffered: VecDeque::new(),
            },
            Self {
                tx: Some(btx),
                rx: arx,
                buffered: VecDeque::new(),
            },
        )
    }
    /// Half-close: the peer reads EOF after its buffered bytes.
    pub fn close_write(&mut self) {
        self.tx = None;
    }
}
impl Read for MemoryTransport {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        while self.buffered.is_empty() {
            match self.rx.recv() {
                Ok(v) => self.buffered.extend(v),
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.buffered.len());
        for byte in &mut out[..n] {
            *byte = self.buffered.pop_front().expect("buffered byte");
        }
        Ok(n)
    }
}
impl Write for MemoryTransport {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.tx
            .as_ref()
            .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?
            .send(bytes.to_vec())
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
