// Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
// SPDX-License-Identifier: MIT OR Apache-2.0
export const PROTOCOL_VERSION_MISMATCH = "PROTOCOL_VERSION_MISMATCH";
export const PROTOCOL_CAPABILITY_MISSING = "PROTOCOL_CAPABILITY_MISSING";
export const IPC_MESSAGE_TOO_LARGE = "IPC_MESSAGE_TOO_LARGE";
export const IPC_PEER_GONE = "IPC_PEER_GONE";
export const IPC_TIMEOUT = "IPC_TIMEOUT";
export const IPC_FRAME_MALFORMED = "IPC_FRAME_MALFORMED";
export const IPC_METHOD_NOT_FOUND = "IPC_METHOD_NOT_FOUND";
export const IPC_CONNECTION_FAILED = "IPC_CONNECTION_FAILED";
export const APPLICATION_ERROR = 1;
export const PARSE_ERROR = -32700;
export const INVALID_REQUEST = -32600;
export const METHOD_NOT_FOUND = -32601;
export const INVALID_PARAMS = -32602;
export const INTERNAL_ERROR = -32603;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const PROTOCOL_MAJOR = 0;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const PROTOCOL_MINOR = 20;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const HANDSHAKE_TIMEOUT_MS = 5000;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const MAX_MESSAGE_BYTES = 1048576;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const READINESS_TIMEOUT_MS = 30000;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const RESTART_MAX = 3;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const RESTART_WINDOW_SEC = 300;
// Candidate: An instance stays off after this many starts in a row that failed or ended before it was ready, however long they took. Settled by supervision and recovery experiments.
export const NEVER_READY_STARTS = 4;
// Candidate: How long playback goes on without core, and how long a request for the transport waits while core is away or is starting. Settled by supervision and recovery experiments.
export const CORE_AWAY_MS = 5000;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const HEARTBEAT_INTERVAL_MS = 1000;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const HEARTBEAT_TIMEOUT_MS = 10000;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const WORKER_HEARTBEAT_TIMEOUT_MS = 30000;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const TASK_UPDATE_HZ = 10;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const COUNTER_UPDATE_HZ = 10;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const CLOCK_REPEAT_HZ = 20;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const CLOCK_READ_ATTEMPTS = 3;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const LOG_ROTATION_BYTES = 16777216;
// Candidate: The most bytes of a line of a JSON log without its end; a longer line loses its long fields. Settled by a run of the log test page in both shells.
export const LOG_LINE_MAX_BYTES = 262144;
// Candidate: The most that maxBytes of log.read counts. Settled by a run of the log test page in both shells.
export const LOG_READ_MAX_BYTES = 65536;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const CRASH_SOCKET_MAX_BYTES = 107;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const AUDITION_RELEASE_MS = 50;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const DEVICE_CHANGED_DEADLINE_MS = 1000;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const RECOVERY_MAX_MS = 10000;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const SHELL_PIN_REFUSED_EXIT = 542441473;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const SHELL_RUNTIME_MISSING_EXIT = 542441474;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const HANG_TERMINATED_EXIT = 542441488;
export const DIAG_KILL_DEFAULT_EXIT_CODE = 1;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const CONTROL_TRAFFIC_BYTES_PER_SEC = 64000;
// Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
export const TEST_SAMPLE_RATE_HZ = 48000;
// Candidate: The draft does not specify a media type; settled by binary-clock interoperability measurements.
export const CLOCK_CONTENT_TYPE = "application/x-utai-clock";
export const JSON_CONTENT_TYPE = "application/vscode-jsonrpc; charset=utf-8";
// Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
export const PIPE_PREFIX = "\\\\.\\pipe\\utai-";
// Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
export const PIPE_GUARDIAN_SUFFIX = "guardian";
// Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
export const PIPE_CORE_SUFFIX = "core";
// Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
export const PIPE_AUDIO_SUFFIX = "audio";
// Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
export const PIPE_AUDIO_CLOCK_SUFFIX = "audio-clock";
// Candidate: Settled by slow-reader, queue fairness and connection shutdown measurements.
export const WRITE_TIMEOUT_MS = 10000;
// Candidate: Settled by clock mapping isolation, security and publisher restart measurements.
export const CLOCK_SECTION_PREFIX = "Local\\utai-";
