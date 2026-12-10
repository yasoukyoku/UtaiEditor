//! Transport-independent framing, typed JSON-RPC and session negotiation.
// SPDX-License-Identifier: MIT OR Apache-2.0
pub mod envelope;
pub mod framing;
pub mod session;
pub mod transport;
pub use envelope::{Decoded, Envelope, Id, RpcError};
pub use framing::{Decoder, Frame};
pub use session::{Clock, Endpoint, Event, Handshake, HandshakeState, Negotiated, Stats};
pub use transport::{MemoryTransport, Transport};

use std::collections::BTreeMap;
use utai_protocol::{constants, types::ErrorObject};
pub fn coded(code: &str, detail: impl Into<String>) -> ErrorObject {
    ErrorObject {
        code: code.into(),
        params: BTreeMap::new(),
        english_detail: detail.into(),
    }
}
pub fn malformed(detail: impl Into<String>) -> ErrorObject {
    coded(constants::IPC_FRAME_MALFORMED, detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    #[test]
    fn byte_stream_half_close_preserves_buffered_data() {
        let (mut a, mut b) = MemoryTransport::pair();
        let stream: &mut dyn Transport = &mut a;
        stream.write_all(b"one").unwrap();
        stream.flush().unwrap();
        a.close_write();
        let mut bytes = Vec::new();
        b.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"one");
        assert_eq!(
            a.write(b"late").unwrap_err().kind(),
            std::io::ErrorKind::BrokenPipe
        );
    }
}
