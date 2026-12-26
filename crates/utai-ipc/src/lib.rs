//! Transport-independent framing, typed JSON-RPC and session negotiation.
#![deny(clippy::undocumented_unsafe_blocks)]
// SPDX-License-Identifier: MIT OR Apache-2.0
pub mod connection;
pub mod envelope;
pub mod names;
pub use connection::{
    Connection, ConnectionEvent, ConnectionOptions, EndReason, HANDSHAKE_LIMIT, PeerHello, Ready,
    SendError, SendWait, Sender,
};
pub use names::RunId;
#[doc(hidden)]
pub mod clock_pattern;
pub mod framing;
#[cfg(windows)]
pub mod pipe;
pub mod session;
pub mod shared_clock;
pub use shared_clock::{ClockPublisher, ClockReadError, ClockReader};
#[cfg(windows)]
pub mod clock_section;
#[cfg(windows)]
pub use clock_section::{ClockSection, ClockSectionName};
#[cfg(windows)]
mod clock_feed;
#[cfg(windows)]
pub use clock_feed::ClockFeed;
pub mod transport;
#[cfg(windows)]
mod windows_security;
pub use envelope::{Decoded, Envelope, Id, RpcError};
pub use framing::{Decoder, Frame, FramingError};
pub use session::{Clock, Endpoint, Event, Handshake, HandshakeState, Negotiated, Stats};
pub use transport::{MemoryTransport, Transport};

use utai_protocol::{constants, types::ErrorObject};
fn coded<const N: usize>(
    code: &str,
    detail: impl Into<String>,
    params: [(&str, serde_json::Value); N],
) -> ErrorObject {
    ErrorObject {
        code: code.into(),
        params: params.into_iter().map(|(k, v)| (k.into(), v)).collect(),
        english_detail: detail.into(),
    }
}
/// A malformed frame or invalid local API argument, attributed to its origin.
pub fn malformed(component: &str, detail: impl Into<String>) -> ErrorObject {
    coded(
        constants::IPC_FRAME_MALFORMED,
        detail,
        [("component", component.into())],
    )
}
pub fn message_too_large(size: usize, limit: usize, detail: impl Into<String>) -> ErrorObject {
    coded(
        constants::IPC_MESSAGE_TOO_LARGE,
        detail,
        [("size_bytes", size.into()), ("limit_bytes", limit.into())],
    )
}
pub fn peer_gone(component: &str, detail: impl Into<String>) -> ErrorObject {
    coded(
        constants::IPC_PEER_GONE,
        detail,
        [("component", component.into())],
    )
}
pub fn timeout(component: &str, timeout_ms: u64, detail: impl Into<String>) -> ErrorObject {
    coded(
        constants::IPC_TIMEOUT,
        detail,
        [
            ("component", component.into()),
            ("timeout_ms", timeout_ms.into()),
        ],
    )
}
pub fn connection_failed(component: &str, os_error: u32, detail: impl Into<String>) -> ErrorObject {
    coded(
        constants::IPC_CONNECTION_FAILED,
        detail,
        [
            ("component", component.into()),
            ("os_error", os_error.into()),
        ],
    )
}
/// Validate protocol parameters without rewriting a peer's error object.
pub fn check_error(error: &ErrorObject, local_role: &str) -> Result<(), ErrorObject> {
    if let Some(required) = constants::error_parameters(&error.code) {
        for name in required {
            if !error.params.contains_key(*name) {
                return Err(malformed(
                    local_role,
                    format!("{} requires parameter {name}", error.code),
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    mod support {
        include!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/mod.rs"));
    }
    use super::*;
    use std::io::{Read, Write};
    #[test]
    fn byte_stream_half_close_preserves_buffered_data() {
        let _watchdog =
            support::Watchdog::new("memory half close", std::time::Duration::from_secs(30));
        let (mut a, mut b) = MemoryTransport::pair();
        let stream: &mut dyn Write = &mut a;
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
