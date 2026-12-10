// SPDX-License-Identifier: MIT OR Apache-2.0
use crate::{coded, malformed};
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
    Header(Vec<u8>),
    Body {
        remaining: usize,
        body: Vec<u8>,
        content_type: Option<String>,
        discard: bool,
    },
}
pub struct Decoder {
    max: usize,
    state: State,
}
impl Decoder {
    pub fn new(max: usize) -> Self {
        Self {
            max,
            state: State::Header(Vec::new()),
        }
    }
    /// Consume arbitrary stream chunks. Oversized bodies are discarded without buffering.
    pub fn feed(&mut self, mut bytes: &[u8]) -> Vec<Result<Frame, ErrorObject>> {
        let mut output = Vec::new();
        while !bytes.is_empty() {
            match &mut self.state {
                State::Header(header) => {
                    header.push(bytes[0]);
                    bytes = &bytes[1..];
                    if header.len() > MAX_HEADER_BYTES {
                        output.push(Err(malformed("header exceeds limit")));
                        self.state = State::Header(Vec::new());
                        continue;
                    }
                    if !header.ends_with(b"\r\n\r\n") {
                        continue;
                    }
                    match parse_header(header) {
                        Ok((size, content_type)) => {
                            let discard = size > self.max;
                            if discard {
                                let mut e = coded(
                                    constants::IPC_MESSAGE_TOO_LARGE,
                                    "message exceeds configured maximum",
                                );
                                e.params.insert("size_bytes".into(), size.into());
                                e.params.insert("limit_bytes".into(), self.max.into());
                                output.push(Err(e));
                            }
                            if size == 0 {
                                output.push(finish(Vec::new(), content_type));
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
                            output.push(Err(e));
                            self.state = State::Header(Vec::new());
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
                            output.push(finish(std::mem::take(body), content_type.take()));
                        }
                        self.state = State::Header(Vec::new());
                    }
                }
            }
        }
        output
    }
    pub fn eof(&mut self) -> Result<(), ErrorObject> {
        let clean = matches!(&self.state,State::Header(h)if h.is_empty());
        self.state = State::Header(Vec::new());
        if clean {
            Ok(())
        } else {
            Err(malformed("truncated frame at end of stream"))
        }
    }
}
fn parse_header(header: &[u8]) -> Result<(usize, Option<String>), ErrorObject> {
    let s = std::str::from_utf8(header).map_err(|_| malformed("header is not ASCII"))?;
    if !s.is_ascii() {
        return Err(malformed("header is not ASCII"));
    }
    let mut size = None;
    let mut content_type = None;
    for line in s
        .strip_suffix("\r\n\r\n")
        .ok_or_else(|| malformed("missing delimiter"))?
        .split("\r\n")
    {
        let (k, v) = line
            .split_once(':')
            .ok_or_else(|| malformed("header requires colon"))?;
        let v = v.trim();
        if k.eq_ignore_ascii_case("Content-Length") {
            if size.is_some() || v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
                return Err(malformed("invalid or duplicate content length"));
            }
            size = Some(
                v.parse()
                    .map_err(|_| malformed("content length overflow"))?,
            );
        } else if k.eq_ignore_ascii_case("Content-Type") {
            if content_type.is_some() {
                return Err(malformed("duplicate content type"));
            }
            content_type = Some(v.to_owned());
        } else if k.is_empty() || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(malformed("invalid header name"));
        }
    }
    Ok((
        size.ok_or_else(|| malformed("missing content length"))?,
        content_type,
    ))
}
fn finish(body: Vec<u8>, content_type: Option<String>) -> Result<Frame, ErrorObject> {
    match content_type.as_deref() {
        Some(t) if t == constants::CLOCK_CONTENT_TYPE => {
            let record: [u8; RECORD_BYTES] = body
                .try_into()
                .map_err(|_| malformed("clock frame must contain 128 bytes"))?;
            ClockRecord::decode(&record)
                .map_err(|e| malformed(format!("invalid clock snapshot: {e:?}")))?;
            Ok(Frame::Clock(record))
        }
        None | Some("application/json") => {
            if body.starts_with(b"UTCK") {
                return Err(malformed("binary clock has wrong content type"));
            }
            Ok(Frame::Json(body))
        }
        Some(t) if t == constants::JSON_CONTENT_TYPE => {
            if body.starts_with(b"UTCK") {
                return Err(malformed("binary clock has wrong content type"));
            }
            Ok(Frame::Json(body))
        }
        _ => Err(malformed("unsupported content type")),
    }
}
