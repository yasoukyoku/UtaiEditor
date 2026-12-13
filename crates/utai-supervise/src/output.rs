// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{Error, Result};
use std::{
    collections::VecDeque,
    fs::File,
    io::{self, BufRead, BufReader, Read},
    os::windows::io::AsRawHandle,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};
use utai_log::TextLog;
pub const LAST_LINES: usize = 20;
pub const MAX_LINE_BYTES: usize = 8 * 1024;
pub const DRAIN_GRACE: Duration = Duration::from_secs(2);
const CUT: &str = " [cut]";
const INVALID_UTF8: &str = " [invalid utf-8]";
struct State {
    tail: VecDeque<String>,
    ended: [bool; 2],
    error: Option<Error>,
}
pub(crate) struct Output {
    file: TextLog,
    state: Mutex<State>,
    changed: Condvar,
}
impl Output {
    pub fn new(file: TextLog) -> Arc<Self> {
        Arc::new(Self {
            file,
            state: Mutex::new(State {
                tail: VecDeque::new(),
                ended: [false; 2],
                error: None,
            }),
            changed: Condvar::new(),
        })
    }
    fn line(&self, stream: usize, bytes: &[u8], cut: bool, invalid: bool) {
        let decoded = String::from_utf8_lossy(bytes);
        // CR inside a line cannot become a physical line break in TextLog.
        let mut text = format!(
            "{} {}",
            if stream == 0 { "out" } else { "err" },
            decoded.replace('\r', "\\r")
        );
        if cut {
            text.push_str(CUT);
        }
        if invalid {
            text.push_str(INVALID_UTF8);
        }
        // The lock covers the file and tail together, so both reflect the same
        // arrival order across the two independent drain threads.
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(error) = self.file.write_line(&text) {
            state
                .error
                .get_or_insert_with(|| Error::io("write child output", error));
        }
        state.tail.push_back(text);
        if state.tail.len() > LAST_LINES {
            state.tail.pop_front();
        }
    }
    pub fn start(self: &Arc<Self>, file: File, stream: usize) -> Result<()> {
        let output = self.clone();
        thread::Builder::new()
            .name(format!("child stream {stream}"))
            .spawn(move || {
                let result = drain(PipeRead(file), |bytes, cut, invalid| {
                    output.line(stream, bytes, cut, invalid)
                });
                let mut state = output.state.lock().unwrap_or_else(PoisonError::into_inner);
                if let Err(error) = result {
                    state
                        .error
                        .get_or_insert_with(|| Error::io("read child output", error));
                }
                state.ended[stream] = true;
                output.changed.notify_all();
            })
            .map_err(|e| Error::io("start output thread", e))?;
        Ok(())
    }
    pub fn wait(&self, deadline: Instant) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        while !state.ended.iter().all(|ended| *ended) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            state = self
                .changed
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
    pub fn snapshot(&self) -> Result<(PathBuf, Vec<String>, Option<Error>)> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Ok((
            self.file
                .current_path()
                .map_err(|e| Error::io("child output path", e))?,
            state.tail.iter().cloned().collect(),
            state.error.clone(),
        ))
    }
    pub fn partial_snapshot(&self) -> (Option<PathBuf>, Vec<String>) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        (
            self.file.current_path().ok(),
            state.tail.iter().cloned().collect(),
        )
    }
}
/// Validate even discarded bytes, retaining at most one incomplete UTF-8 scalar.
#[derive(Default)]
struct Utf8 {
    pending: Vec<u8>,
    invalid: bool,
}
impl Utf8 {
    fn feed(&mut self, bytes: &[u8]) {
        let joined;
        let mut bytes = if self.pending.is_empty() {
            bytes
        } else {
            joined = [self.pending.as_slice(), bytes].concat();
            self.pending.clear();
            &joined
        };
        loop {
            match std::str::from_utf8(bytes) {
                Ok(_) => break,
                Err(error) => {
                    bytes = &bytes[error.valid_up_to()..];
                    match error.error_len() {
                        Some(size) => {
                            self.invalid = true;
                            bytes = &bytes[size..];
                        }
                        None => {
                            self.pending.extend_from_slice(bytes);
                            break;
                        }
                    }
                }
            }
        }
    }
    fn invalid(&self) -> bool {
        self.invalid || !self.pending.is_empty()
    }
}
struct PipeRead(File);
impl Read for PipeRead {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        use windows_sys::Win32::{
            Foundation::{ERROR_BROKEN_PIPE, ERROR_HANDLE_EOF},
            Storage::FileSystem::ReadFile,
        };
        if bytes.is_empty() {
            return Ok(0);
        }
        loop {
            let mut count = 0;
            // SAFETY: This owned pipe is synchronous; the output slice and count are live.
            let ok = unsafe {
                ReadFile(
                    self.0.as_raw_handle(),
                    bytes.as_mut_ptr(),
                    bytes.len().min(u32::MAX as usize) as u32,
                    &mut count,
                    std::ptr::null_mut(),
                )
            };
            if ok != 0 {
                if count != 0 {
                    return Ok(count as usize);
                }
                // A successful zero-byte read is a zero-length write, not EOF.
                continue;
            }
            let error = io::Error::last_os_error();
            return match error.raw_os_error().map(|code| code as u32) {
                Some(ERROR_BROKEN_PIPE | ERROR_HANDLE_EOF) => Ok(0),
                _ => Err(error),
            };
        }
    }
}
fn drain(file: impl std::io::Read, mut line: impl FnMut(&[u8], bool, bool)) -> std::io::Result<()> {
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut kept = Vec::with_capacity(MAX_LINE_BYTES);
    let (mut total, mut last, mut any) = (0usize, None, false);
    let mut utf8 = Utf8::default();
    loop {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            break;
        }
        let consumed = buffer.len();
        for slice in buffer.split_inclusive(|b| *b == b'\n') {
            let (part, ended) = match slice.strip_suffix(b"\n") {
                Some(part) => (part, true),
                None => (slice, false),
            };
            any = true;
            utf8.feed(part);
            total = total.saturating_add(part.len());
            last = part.last().copied().or(last);
            let take = part.len().min(MAX_LINE_BYTES + 1 - kept.len());
            kept.extend_from_slice(&part[..take]);
            if ended {
                let content_len = total - usize::from(last == Some(b'\r'));
                let cut = content_len > MAX_LINE_BYTES;
                kept.truncate(content_len.min(MAX_LINE_BYTES));
                emit(&kept, cut, &utf8, &mut line);
                kept.clear();
                total = 0;
                last = None;
                any = false;
                utf8 = Utf8::default();
            }
        }
        reader.consume(consumed);
    }
    if any {
        kept.truncate(MAX_LINE_BYTES);
        emit(&kept, total > MAX_LINE_BYTES, &utf8, &mut line);
    }
    Ok(())
}
fn emit(kept: &[u8], cut: bool, utf8: &Utf8, line: &mut impl FnMut(&[u8], bool, bool)) {
    // A cut through a valid multibyte scalar should not invent invalid UTF-8.
    let kept = if cut {
        match std::str::from_utf8(kept) {
            Err(e) if e.error_len().is_none() => &kept[..e.valid_up_to()],
            _ => kept,
        }
    } else {
        kept
    };
    line(kept, cut, utf8.invalid());
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Chunks<'a>(&'a [u8], usize);
    impl Read for Chunks<'_> {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            let size = output.len().min(self.0.len()).min(self.1);
            output[..size].copy_from_slice(&self.0[..size]);
            self.0 = &self.0[size..];
            Ok(size)
        }
    }
    #[test]
    fn crlf_does_not_count_towards_the_line_limit() {
        for size in [MAX_LINE_BYTES - 1, MAX_LINE_BYTES, MAX_LINE_BYTES + 1] {
            let mut input = vec![b'x'; size];
            input.extend_from_slice(b"\r\n");
            for chunk_size in [1, MAX_LINE_BYTES + 1] {
                let mut lines = vec![];
                // Include a CR and LF delivered in different read buffers.
                drain(Chunks(&input, chunk_size), |b, c, i| {
                    lines.push((b.to_vec(), c, i))
                })
                .unwrap();
                assert_eq!(
                    lines,
                    vec![(
                        vec![b'x'; size.min(MAX_LINE_BYTES)],
                        size > MAX_LINE_BYTES,
                        false
                    )]
                );
            }
        }
    }
    #[test]
    fn stream_splitting_caps_lines_and_marks_invalid_bytes() {
        let input = [
            b"first\r\n".as_slice(),
            &vec![b'a'; MAX_LINE_BYTES + 100],
            b"\nlast\xff",
        ]
        .concat();
        let mut lines = Vec::new();
        drain(input.as_slice(), |b, c, i| lines.push((b.to_vec(), c, i))).unwrap();
        assert_eq!(lines[0], (b"first".to_vec(), false, false));
        assert_eq!(lines[1].0.len(), MAX_LINE_BYTES);
        assert!(lines[1].1 && !lines[1].2);
        assert!(lines[2].2);
        assert_eq!(lines.len(), 3);
    }
}
