// Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
// SPDX-License-Identifier: MIT OR Apache-2.0
pub const PROTOCOL_VERSION_MISMATCH: &str = "PROTOCOL_VERSION_MISMATCH";
pub const PROTOCOL_CAPABILITY_MISSING: &str = "PROTOCOL_CAPABILITY_MISSING";
pub const IPC_MESSAGE_TOO_LARGE: &str = "IPC_MESSAGE_TOO_LARGE";
pub const IPC_PEER_GONE: &str = "IPC_PEER_GONE";
pub const IPC_TIMEOUT: &str = "IPC_TIMEOUT";
pub const IPC_FRAME_MALFORMED: &str = "IPC_FRAME_MALFORMED";
pub const IPC_METHOD_NOT_FOUND: &str = "IPC_METHOD_NOT_FOUND";
pub const IPC_CONNECTION_FAILED: &str = "IPC_CONNECTION_FAILED";
/// Declared message parameters from the protocol error catalogue.
pub const ERROR_PARAMETERS: &[(&str, &[&str])] = &[
    (
        PROTOCOL_VERSION_MISMATCH,
        &["component", "expected_version", "actual_version"],
    ),
    (PROTOCOL_CAPABILITY_MISSING, &["component", "capability"]),
    (IPC_MESSAGE_TOO_LARGE, &["size_bytes", "limit_bytes"]),
    (IPC_PEER_GONE, &["component"]),
    (IPC_TIMEOUT, &["component", "timeout_ms"]),
    (IPC_FRAME_MALFORMED, &["component"]),
    (IPC_METHOD_NOT_FOUND, &["component", "method"]),
    (IPC_CONNECTION_FAILED, &["component", "os_error"]),
];
pub fn error_parameters(code: &str) -> Option<&'static [&'static str]> {
    ERROR_PARAMETERS
        .iter()
        .find(|entry| entry.0 == code)
        .map(|entry| entry.1)
}
pub const APPLICATION_ERROR: i32 = 1;
pub const PARSE_ERROR: i32 = -32700;
pub const INVALID_REQUEST: i32 = -32600;
pub const METHOD_NOT_FOUND: i32 = -32601;
pub const INVALID_PARAMS: i32 = -32602;
pub const INTERNAL_ERROR: i32 = -32603;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const PROTOCOL_MAJOR: u64 = 0;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const PROTOCOL_MINOR: u64 = 21;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const HANDSHAKE_TIMEOUT_MS: u64 = 5000;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const MAX_MESSAGE_BYTES: u64 = 1048576;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const READINESS_TIMEOUT_MS: u64 = 30000;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const RESTART_MAX: u64 = 3;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const RESTART_WINDOW_SEC: u64 = 300;
/// Candidate: An instance stays off after this many starts in a row that failed or ended before it was ready, however long they took. Settled by supervision and recovery experiments.
pub const NEVER_READY_STARTS: u64 = 4;
/// Candidate: How long playback goes on without core, and how long a request for the transport waits while core is away or is starting. Settled by supervision and recovery experiments.
pub const CORE_AWAY_MS: u64 = 5000;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const HEARTBEAT_INTERVAL_MS: u64 = 1000;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const HEARTBEAT_TIMEOUT_MS: u64 = 10000;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const WORKER_HEARTBEAT_TIMEOUT_MS: u64 = 30000;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const TASK_UPDATE_HZ: u64 = 10;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const COUNTER_UPDATE_HZ: u64 = 10;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const CLOCK_REPEAT_HZ: u64 = 20;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const CLOCK_READ_ATTEMPTS: u64 = 3;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const LOG_ROTATION_BYTES: u64 = 16777216;
/// Candidate: The most bytes of a line of a JSON log without its end; a longer line loses its long fields. Settled by a run of the log test page in both shells.
pub const LOG_LINE_MAX_BYTES: u64 = 262144;
/// Candidate: The most that maxBytes of log.read counts. Settled by a run of the log test page in both shells.
pub const LOG_READ_MAX_BYTES: u64 = 65536;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const CRASH_SOCKET_MAX_BYTES: u64 = 107;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const AUDITION_RELEASE_MS: u64 = 50;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const DEVICE_CHANGED_DEADLINE_MS: u64 = 1000;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const RECOVERY_MAX_MS: u64 = 10000;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const SHELL_PIN_REFUSED_EXIT: u64 = 542441473;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const SHELL_RUNTIME_MISSING_EXIT: u64 = 542441474;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const HANG_TERMINATED_EXIT: u64 = 542441488;
pub const DIAG_KILL_DEFAULT_EXIT_CODE: u64 = 1;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const CONTROL_TRAFFIC_BYTES_PER_SEC: u64 = 64000;
/// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
pub const TEST_SAMPLE_RATE_HZ: u64 = 48000;
/// Candidate: The draft does not specify a media type; settled by binary-clock interoperability measurements.
pub const CLOCK_CONTENT_TYPE: &str = "application/x-utai-clock";
pub const JSON_CONTENT_TYPE: &str = "application/vscode-jsonrpc; charset=utf-8";
/// Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
pub const PIPE_PREFIX: &str = "\\\\.\\pipe\\utai-";
/// Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
pub const PIPE_GUARDIAN_SUFFIX: &str = "guardian";
/// Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
pub const PIPE_CORE_SUFFIX: &str = "core";
/// Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
pub const PIPE_AUDIO_SUFFIX: &str = "audio";
/// Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
pub const PIPE_AUDIO_CLOCK_SUFFIX: &str = "audio-clock";
/// Candidate: Settled by slow-reader, queue fairness and connection shutdown measurements.
pub const WRITE_TIMEOUT_MS: u64 = 10000;
/// Candidate: Settled by clock mapping isolation, security and publisher restart measurements.
pub const CLOCK_SECTION_PREFIX: &str = "Local\\utai-";
