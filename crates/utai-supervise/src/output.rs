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
/// For stdout that carries the child's own log: an event with many fields is longer than a line of text. The contract's
/// `logLineMaxBytes`, like the lines of every JSON log.
pub const MAX_EVENT_BYTES: usize = utai_protocol::constants::LOG_LINE_MAX_BYTES as usize;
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
    /// The child's own log, if it writes finished lines of it to stdout.
    events: Option<TextLog>,
    state: Mutex<State>,
    changed: Condvar,
}
impl Output {
    pub fn new(file: TextLog, events: Option<TextLog>) -> Arc<Self> {
        Arc::new(Self {
            file,
            events,
            state: Mutex::new(State {
                tail: VecDeque::new(),
                ended: [false; 2],
                error: None,
            }),
            changed: Condvar::new(),
        })
    }
    fn failed(&self, error: Error) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.error.get_or_insert(error);
    }
    fn line(&self, stream: usize, bytes: &[u8], cut: bool, invalid: bool) {
        if stream == 0
            && !cut
            && let Some(events) = &self.events
            && let Ok(event) = std::str::from_utf8(bytes)
            && utai_log::is_event(event)
        {
            match events.write_line(event) {
                Ok(()) => return,
                // It goes on as text, so that it is not lost.
                Err(error) => self.failed(Error::io("write child event", error)),
            }
        }
        let (bytes, cut) = if bytes.len() > MAX_LINE_BYTES {
            (whole_scalars(&bytes[..MAX_LINE_BYTES]), true)
        } else {
            (bytes, cut)
        };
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
        // When the line was read, under the lock, so that the times rise with the lines of the file. Without a time the
        // line is written without one.
        if let Ok(time) = utai_log::timestamp() {
            text = format!("{time} {text}");
        }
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
            .spawn(move || output.read(PipeRead(file), stream))
            .map_err(|e| Error::io("start output thread", e))?;
        Ok(())
    }
    fn read(&self, source: impl Read, stream: usize) {
        let limit = if stream == 0 && self.events.is_some() {
            MAX_EVENT_BYTES
        } else {
            MAX_LINE_BYTES
        };
        let result = drain(source, limit, |bytes, cut, invalid| {
            self.line(stream, bytes, cut, invalid)
        });
        if let Err(error) = result {
            self.failed(Error::io("read child output", error));
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.ended[stream] = true;
        self.changed.notify_all();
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
fn drain(file: impl Read, limit: usize, mut line: impl FnMut(&[u8], bool, bool)) -> io::Result<()> {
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
            let take = part.len().min(limit + 1 - kept.len());
            kept.extend_from_slice(&part[..take]);
            if ended {
                let content_len = total - usize::from(last == Some(b'\r'));
                let cut = content_len > limit;
                kept.truncate(content_len.min(limit));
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
        kept.truncate(limit);
        emit(&kept, total > limit, &utf8, &mut line);
    }
    Ok(())
}
fn emit(kept: &[u8], cut: bool, utf8: &Utf8, line: &mut impl FnMut(&[u8], bool, bool)) {
    let kept = if cut { whole_scalars(kept) } else { kept };
    line(kept, cut, utf8.invalid());
}
/// A cut through a valid multibyte scalar should not invent invalid UTF-8.
fn whole_scalars(bytes: &[u8]) -> &[u8] {
    match std::str::from_utf8(bytes) {
        Err(e) if e.error_len().is_none() => &bytes[..e.valid_up_to()],
        _ => bytes,
    }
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
                drain(Chunks(&input, chunk_size), MAX_LINE_BYTES, |b, c, i| {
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
        drain(input.as_slice(), MAX_LINE_BYTES, |b, c, i| {
            lines.push((b.to_vec(), c, i))
        })
        .unwrap();
        assert_eq!(lines[0], (b"first".to_vec(), false, false));
        assert_eq!(lines[1].0.len(), MAX_LINE_BYTES);
        assert!(lines[1].1 && !lines[1].2);
        assert!(lines[2].2);
        assert_eq!(lines.len(), 3);
    }

    /// An empty folder of the test and a run id.
    fn folder() -> (PathBuf, String) {
        let run = format!("{:032x}", std::process::id());
        let folder = std::env::temp_dir().join(format!(
            "supervise-output-test-{run}-{:?}",
            thread::current().id()
        ));
        std::fs::create_dir(&folder).unwrap();
        (folder, run)
    }

    /// A line of the text log without its time, which it must have.
    fn untimed(line: &str) -> &str {
        let time = line.get(..utai_log::TIMESTAMP_BYTES);
        assert!(time.is_some_and(utai_log::is_timestamp), "{line:?}");
        utai_log::without_time(line)
    }

    /// Lets an output read a stream and returns the child's own log and the text log, the latter two without times.
    fn written(input: &[u8], stream: usize, events: bool) -> (String, String, Vec<String>) {
        let (folder, run) = folder();
        let text = TextLog::new(&folder, "child", &run, u64::MAX).unwrap();
        let events = events.then(|| TextLog::events(&folder, "child", &run, u64::MAX).unwrap());
        let output = Output::new(text, events);
        output.read(Chunks(input, 4096), stream);
        let (path, tail, error) = output.snapshot().unwrap();
        assert!(error.is_none(), "{error:?}");
        let stem = format!("child.{}.0.jsonl", &run[..8]);
        let own = std::fs::read_to_string(folder.join(stem)).unwrap_or_default();
        let other = std::fs::read_to_string(path).unwrap();
        // The tail has the last lines of the file, with the same times.
        let lines: Vec<_> = other.lines().collect();
        assert_eq!(tail, lines[lines.len().saturating_sub(LAST_LINES)..]);
        drop(output);
        std::fs::remove_dir_all(folder).unwrap();
        let other = other.split_inclusive('\n').map(untimed).collect();
        let tail = tail.iter().map(|line| untimed(line).to_owned()).collect();
        (own, other, tail)
    }

    /// Gives a line, then waits before it gives the next one.
    struct Slow(Vec<&'static [u8]>);
    impl Read for Slow {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            if self.0.is_empty() {
                return Ok(0);
            }
            if self.0.len() == 1 {
                thread::sleep(Duration::from_millis(300));
            }
            let chunk = self.0.remove(0);
            output[..chunk.len()].copy_from_slice(chunk);
            Ok(chunk.len())
        }
    }

    /// The guardian's tests measure the time between two lines; this one shows that a stream has more than one.
    #[test]
    fn each_line_has_the_time_at_which_it_was_read() {
        let (folder, run) = folder();
        let text = TextLog::new(&folder, "child", &run, u64::MAX).unwrap();
        let output = Output::new(text, None);
        output.read(Slow(vec![b"first\n", b"second\n"]), 1);
        let (_, tail, _) = output.snapshot().unwrap();
        let [first, second] = [0, 1].map(|index| tail[index].split_at(utai_log::TIMESTAMP_BYTES));
        assert_eq!([first.1, second.1], [" err first", " err second"]);
        // Both have the same offset, so the later time is the greater text.
        assert!(first.0 < second.0, "{tail:?}");
        drop(output);
        std::fs::remove_dir_all(folder).unwrap();
    }
    fn event(size: usize) -> String {
        let head = r#"{"t":"now","lvl":"info","evt":"a.b","msg":""#;
        format!("{head}{}\"}}", "x".repeat(size - head.len() - 2))
    }
    #[test]
    fn events_on_stdout_go_to_the_log_of_the_child_unchanged() {
        let (small, largest, over) = (
            event(60),
            event(MAX_EVENT_BYTES),
            event(MAX_EVENT_BYTES + 1),
        );
        let long = "\u{e9}".repeat(MAX_LINE_BYTES);
        let input =
            format!("{small}\r\n\nplain\n{largest}\n{over}\n{long}\n{{\"t\":\"now\"}}\n{small}");
        let (own, other, tail) = written(input.as_bytes(), 0, true);
        assert_eq!(own, format!("{small}\n{largest}\n{small}\n"));
        let other: Vec<_> = other.lines().collect();
        assert_eq!(other.len(), 5);
        assert_eq!(other[..2], ["out ", "out plain"]);
        assert_eq!(other[2], format!("out {}{CUT}", &over[..MAX_LINE_BYTES]));
        assert_eq!(
            other[3],
            format!("out {}{CUT}", "\u{e9}".repeat(MAX_LINE_BYTES / 2))
        );
        assert_eq!(other[4], "out {\"t\":\"now\"}");
        assert_eq!(tail, other);
    }
    #[test]
    fn events_are_text_on_stderr_and_for_a_child_that_writes_its_own_log() {
        let input = format!("{}\n", event(60));
        for (stream, events, name) in [(1, true, "err"), (0, false, "out")] {
            let (own, other, _) = written(input.as_bytes(), stream, events);
            assert_eq!((own.as_str(), other), ("", format!("{name} {input}")));
        }
    }
    #[test]
    fn an_event_with_a_broken_byte_is_text() {
        let whole = event(60);
        let input = [
            &whole.as_bytes()[..50],
            b"\xff",
            &whole.as_bytes()[50..],
            b"\n",
        ]
        .concat();
        let (own, other, _) = written(&input, 0, true);
        let text = format!(
            "out {}\u{fffd}{}{INVALID_UTF8}\n",
            &whole[..50],
            &whole[50..]
        );
        assert_eq!((own.as_str(), other), ("", text));
    }

    #[test]
    fn an_event_that_cannot_be_written_is_text() {
        let (folder, run) = folder();
        let text = TextLog::new(&folder, "child", &run, u64::MAX).unwrap();
        let events = TextLog::events(&folder, "child", &run, 1).unwrap();
        // Every name that is tried for the next file is taken.
        for index in 1..=utai_log::NAMES_TRIED {
            let name = format!("child.{}.{index}.jsonl", &run[..8]);
            std::fs::write(folder.join(name), "").unwrap();
        }
        let output = Output::new(text, Some(events));
        let (first, second) = (event(60), event(61));
        output.read(Chunks(format!("{first}\n{second}\n").as_bytes(), 4096), 0);
        let (path, tail, error) = output.snapshot().unwrap();
        assert_eq!(error.map(|error| error.call), Some("write child event"));
        let written = std::fs::read_to_string(path).unwrap();
        assert_eq!(untimed(&written), format!("out {second}\n"));
        assert_eq!(tail.len(), 1);
        assert_eq!(untimed(&tail[0]), format!("out {second}"));
        let own = folder.join(format!("child.{}.0.jsonl", &run[..8]));
        assert_eq!(std::fs::read_to_string(own).unwrap(), format!("{first}\n"));
        drop(output);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_line_that_ended_with_the_child_is_text() {
        let whole = event(60);
        let (own, other, _) = written(&whole.as_bytes()[..50], 0, true);
        assert_eq!(
            (own.as_str(), other),
            ("", format!("out {}\n", &whole[..50]))
        );
    }
}
