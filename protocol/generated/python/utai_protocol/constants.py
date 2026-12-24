# Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
# SPDX-License-Identifier: MIT OR Apache-2.0
PROTOCOL_VERSION_MISMATCH = "PROTOCOL_VERSION_MISMATCH"
PROTOCOL_CAPABILITY_MISSING = "PROTOCOL_CAPABILITY_MISSING"
IPC_MESSAGE_TOO_LARGE = "IPC_MESSAGE_TOO_LARGE"
IPC_PEER_GONE = "IPC_PEER_GONE"
IPC_TIMEOUT = "IPC_TIMEOUT"
IPC_FRAME_MALFORMED = "IPC_FRAME_MALFORMED"
IPC_METHOD_NOT_FOUND = "IPC_METHOD_NOT_FOUND"
IPC_CONNECTION_FAILED = "IPC_CONNECTION_FAILED"
APPLICATION_ERROR = 1
PARSE_ERROR = -32700
INVALID_REQUEST = -32600
METHOD_NOT_FOUND = -32601
INVALID_PARAMS = -32602
INTERNAL_ERROR = -32603
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
PROTOCOL_MAJOR = 0
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
PROTOCOL_MINOR = 21
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
HANDSHAKE_TIMEOUT_MS = 5000
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
MAX_MESSAGE_BYTES = 1048576
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
READINESS_TIMEOUT_MS = 30000
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
RESTART_MAX = 3
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
RESTART_WINDOW_SEC = 300
# Candidate: An instance stays off after this many starts in a row that failed or ended before it was ready, however long they took. Settled by supervision and recovery experiments.
NEVER_READY_STARTS = 4
# Candidate: How long playback goes on without core, and how long a request for the transport waits while core is away or is starting. Settled by supervision and recovery experiments.
CORE_AWAY_MS = 5000
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
HEARTBEAT_INTERVAL_MS = 1000
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
HEARTBEAT_TIMEOUT_MS = 10000
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
WORKER_HEARTBEAT_TIMEOUT_MS = 30000
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
TASK_UPDATE_HZ = 10
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
COUNTER_UPDATE_HZ = 10
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
CLOCK_REPEAT_HZ = 20
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
CLOCK_READ_ATTEMPTS = 3
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
LOG_ROTATION_BYTES = 16777216
# Candidate: The most bytes of a line of a JSON log without its end; a longer line loses its long fields. Settled by a run of the log test page in both shells.
LOG_LINE_MAX_BYTES = 262144
# Candidate: The most that maxBytes of log.read counts. Settled by a run of the log test page in both shells.
LOG_READ_MAX_BYTES = 65536
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
CRASH_SOCKET_MAX_BYTES = 107
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
AUDITION_RELEASE_MS = 50
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
DEVICE_CHANGED_DEADLINE_MS = 1000
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
RECOVERY_MAX_MS = 10000
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
SHELL_PIN_REFUSED_EXIT = 542441473
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
SHELL_RUNTIME_MISSING_EXIT = 542441474
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
HANG_TERMINATED_EXIT = 542441488
DIAG_KILL_DEFAULT_EXIT_CODE = 1
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
CONTROL_TRAFFIC_BYTES_PER_SEC = 64000
# Candidate: Settled by the corresponding shell, supervision, audio and traffic measurements.
TEST_SAMPLE_RATE_HZ = 48000
# Candidate: The draft does not specify a media type; settled by binary-clock interoperability measurements.
CLOCK_CONTENT_TYPE = 'application/x-utai-clock'
JSON_CONTENT_TYPE = 'application/vscode-jsonrpc; charset=utf-8'
# Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
PIPE_PREFIX = '\\\\.\\pipe\\utai-'
# Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
PIPE_GUARDIAN_SUFFIX = 'guardian'
# Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
PIPE_CORE_SUFFIX = 'core'
# Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
PIPE_AUDIO_SUFFIX = 'audio'
# Candidate: Settled by named-pipe interoperability and per-run isolation measurements.
PIPE_AUDIO_CLOCK_SUFFIX = 'audio-clock'
# Candidate: Settled by slow-reader, queue fairness and connection shutdown measurements.
WRITE_TIMEOUT_MS = 10000
# Candidate: Settled by clock mapping isolation, security and publisher restart measurements.
CLOCK_SECTION_PREFIX = 'Local\\utai-'
