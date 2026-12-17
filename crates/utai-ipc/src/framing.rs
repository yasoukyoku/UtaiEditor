// SPDX-License-Identifier: MIT OR Apache-2.0
use crate::{malformed, message_too_large};
use utai_protocol::{
    clock::{ClockRecord, RECORD_BYTES},
    constants,
    types::ErrorObject,
};
const MAX_HEADER_BYTES: usize = 8192;
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    Json(Vec<u8>),
    Clock([u8; RECORD_BYTES]),
}
impl Frame {
    pub fn encode(&self) -> Vec<u8> {
        let (body, content_type): (&[u8], Option<&str>) = match self {
            Self::Json(b) => (b, None),
            Self::Clock(b) => (b, Some(constants::CLOCK_CONTENT_TYPE)),
        };
        let mut header = format!("Content-Length: {}\r\n", body.len());
        if let Some(t) = content_type {
            header += &format!("Content-Type: {t}\r\n");
        }
        header += "\r\n";
        let mut out = header.into_bytes();
        out.extend_from_slice(body);
        out
    }
    pub fn body_len(&self) -> usize {
        match self {
            Self::Json(b) => b.len(),
            Self::Clock(b) => b.len(),
        }
    }
}
enum State {
    Stopped,
    Header(Vec<u8>),
    Body {
        remaining: usize,
        body: Vec<u8>,
        content_type: Option<String>,
        discard: bool,
    },
}
/// A framing diagnostic and whether the stream position can still be trusted.
#[derive(Debug, Clone, PartialEq)]
pub struct FramingError {
    pub error: ErrorObject,
    pub fatal: bool,
    /// Body bytes consumed or announced; zero when the header is broken.
    pub body_len: usize,
}
impl std::ops::Deref for FramingError {
    type Target = ErrorObject;
    fn deref(&self) -> &Self::Target {
        &self.error
    }
}
fn diagnostic(error: ErrorObject, fatal: bool) -> FramingError {
    body_diagnostic(error, fatal, 0)
}
fn body_diagnostic(error: ErrorObject, fatal: bool, body_len: usize) -> FramingError {
    FramingError {
        error,
        fatal,
        body_len,
    }
}
pub struct Decoder {
    max: usize,
    peer_role: String,
    state: State,
    unfinished: Option<usize>,
}
impl Decoder {
    pub fn new(max: usize, peer_role: &str) -> Self {
        Self {
            max,
            peer_role: peer_role.into(),
            state: State::Header(Vec::new()),
            unfinished: None,
        }
    }
    /// Consume arbitrary stream chunks. Oversized bodies are discarded without buffering.
    pub fn feed(&mut self, mut bytes: &[u8]) -> Vec<Result<Frame, FramingError>> {
        let mut output = Vec::new();
        while !bytes.is_empty() {
            match &mut self.state {
                State::Stopped => break,
                State::Header(header) => {
                    header.push(bytes[0]);
                    bytes = &bytes[1..];
                    if header.len() > MAX_HEADER_BYTES {
                        output.push(Err(diagnostic(
                            malformed(&self.peer_role, "header exceeds limit"),
                            true,
                        )));
                        self.state = State::Stopped;
                        continue;
                    }
                    if !header.ends_with(b"\r\n\r\n") {
                        continue;
                    }
                    match parse_header(header, &self.peer_role) {
                        Ok((size, content_type)) => {
                            let discard = size > self.max;
                            if discard {
                                let e = message_too_large(
                                    size,
                                    self.max,
                                    "message exceeds configured maximum",
                                );
                                output.push(Err(body_diagnostic(e, false, size)));
                            }
                            if size == 0 {
                                output.push(
                                    finish(Vec::new(), content_type, &self.peer_role)
                                        .map_err(|e| diagnostic(e, false)),
                                );
                                self.state = State::Header(Vec::new());
                            } else {
                                self.state = State::Body {
                                    remaining: size,
                                    body: Vec::new(),
                                    content_type,
                                    discard,
                                };
                            }
                        }
                        Err(e) => {
                            output.push(Err(diagnostic(e, true)));
                            self.state = State::Stopped;
                        }
                    }
                }
                State::Body {
                    remaining,
                    body,
                    content_type,
                    discard,
                } => {
                    let n = (*remaining).min(bytes.len());
                    if !*discard {
                        body.extend_from_slice(&bytes[..n]);
                    }
                    bytes = &bytes[n..];
                    *remaining -= n;
                    if *remaining == 0 {
                        if !*discard {
                            let size = body.len();
                            output.push(
                                finish(std::mem::take(body), content_type.take(), &self.peer_role)
                                    .map_err(|e| body_diagnostic(e, false, size)),
                            );
                        }
                        self.state = State::Header(Vec::new());
                    }
                }
            }
        }
        output
    }
    pub fn eof(&mut self) -> Result<(), ErrorObject> {
        if self.is_fatal() {
            return Ok(());
        }
        let clean = matches!(&self.state,State::Header(h)if h.is_empty());
        if self.unfinished.is_none() {
            self.unfinished = match &self.state {
                State::Header(header) if !header.is_empty() => Some(0),
                State::Body {
                    body,
                    discard: false,
                    ..
                } => Some(body.len()),
                _ => None,
            };
        }
        self.state = State::Header(Vec::new());
        if clean {
            Ok(())
        } else {
            Err(malformed(
                &self.peer_role,
                "truncated frame at end of stream",
            ))
        }
    }
    /// Ends decoding and takes the unfinished frame once, including after `eof`.
    /// An oversized body's diagnostic already accounts for that entire frame.
    pub(crate) fn take_unfinished_frame(&mut self) -> Option<usize> {
        let _ = self.eof();
        self.unfinished.take()
    }
    pub fn set_peer_role(&mut self, role: &str) {
        self.peer_role = role.into();
    }
    /// A fatal header error permanently stops this decoder, including at EOF.
    pub fn is_fatal(&self) -> bool {
        matches!(self.state, State::Stopped)
    }
}
fn parse_header(header: &[u8], component: &str) -> Result<(usize, Option<String>), ErrorObject> {
    let s = std::str::from_utf8(header).map_err(|_| malformed(component, "header is not ASCII"))?;
    if !s.is_ascii() {
        return Err(malformed(component, "header is not ASCII"));
    }
    let mut size = None;
    let mut content_type = None;
    for line in s
        .strip_suffix("\r\n\r\n")
        .ok_or_else(|| malformed(component, "missing delimiter"))?
        .split("\r\n")
    {
        let (k, v) = line
            .split_once(':')
            .ok_or_else(|| malformed(component, "header requires colon"))?;
        let v = v.trim();
        if k.eq_ignore_ascii_case("Content-Length") {
            if size.is_some() || v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
                return Err(malformed(component, "invalid or duplicate content length"));
            }
            size = Some(
                v.parse::<u32>()
                    .map_err(|_| malformed(component, "content length overflow"))?,
            );
        } else if k.eq_ignore_ascii_case("Content-Type") {
            if content_type.is_some() {
                return Err(malformed(component, "duplicate content type"));
            }
            content_type = Some(v.to_owned());
        } else if k.is_empty() || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(malformed(component, "invalid header name"));
        }
    }
    Ok((
        size.ok_or_else(|| malformed(component, "missing content length"))? as usize,
        content_type,
    ))
}
fn finish(
    body: Vec<u8>,
    content_type: Option<String>,
    component: &str,
) -> Result<Frame, ErrorObject> {
    match content_type.as_deref() {
        Some(t) if t == constants::CLOCK_CONTENT_TYPE => {
            let record: [u8; RECORD_BYTES] = body
                .try_into()
                .map_err(|_| malformed(component, "clock frame must contain 128 bytes"))?;
            ClockRecord::decode(&record)
                .map_err(|e| malformed(component, format!("invalid clock snapshot: {e:?}")))?;
            Ok(Frame::Clock(record))
        }
        None | Some("application/json") => {
            if body.starts_with(b"UTCK") {
                return Err(malformed(component, "binary clock has wrong content type"));
            }
            Ok(Frame::Json(body))
        }
        Some(t) if t == constants::JSON_CONTENT_TYPE => {
            if body.starts_with(b"UTCK") {
                return Err(malformed(component, "binary clock has wrong content type"));
            }
            Ok(Frame::Json(body))
        }
        _ => Err(malformed(component, "unsupported content type")),
    }
}
