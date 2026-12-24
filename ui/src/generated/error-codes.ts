// Generated from protocol/schema/error-codes.tsv and crates/utai-errors/codes.tsv.
// Run tools/ci/gen_error_codes.py; do not edit.
export const errorCodes = {
  "PROTOCOL_VERSION_MISMATCH": {
    "params": [
      "component",
      "expected_version",
      "actual_version"
    ],
    "fluentId": "error-protocol-version-mismatch"
  },
  "PROTOCOL_CAPABILITY_MISSING": {
    "params": [
      "component",
      "capability"
    ],
    "fluentId": "error-protocol-capability-missing"
  },
  "IPC_MESSAGE_TOO_LARGE": {
    "params": [
      "size_bytes",
      "limit_bytes"
    ],
    "fluentId": "error-ipc-message-too-large"
  },
  "IPC_PEER_GONE": {
    "params": [
      "component"
    ],
    "fluentId": "error-ipc-peer-gone"
  },
  "IPC_TIMEOUT": {
    "params": [
      "component",
      "timeout_ms"
    ],
    "fluentId": "error-ipc-timeout"
  },
  "IPC_FRAME_MALFORMED": {
    "params": [
      "component"
    ],
    "fluentId": "error-ipc-frame-malformed"
  },
  "IPC_METHOD_NOT_FOUND": {
    "params": [
      "component",
      "method"
    ],
    "fluentId": "error-ipc-method-not-found"
  },
  "IPC_CONNECTION_FAILED": {
    "params": [
      "component",
      "os_error"
    ],
    "fluentId": "error-ipc-connection-failed"
  },
  "UI_AUDIO_EMITTED": {
    "params": [],
    "fluentId": "error-ui-audio-emitted"
  },
  "UI_AUDIO_API_ACCESS": {
    "params": [
      "api"
    ],
    "fluentId": "error-ui-audio-api-access"
  },
  "SHELL_PIN_CHECK_FAILED": {
    "params": [
      "check"
    ],
    "fluentId": "error-shell-pin-check-failed"
  },
  "SHELL_RUNTIME_MISSING": {
    "params": [
      "path"
    ],
    "fluentId": "error-shell-runtime-missing"
  },
  "SHELL_RUNTIME_ACL_FAILED": {
    "params": [
      "path",
      "os_error"
    ],
    "fluentId": "error-shell-runtime-acl-failed"
  },
  "SHELL_WINDOW_FAILED": {
    "params": [],
    "fluentId": "error-shell-window-failed"
  },
  "STORAGE_CANNOT_READ": {
    "params": [
      "path",
      "os_error"
    ],
    "fluentId": "error-storage-cannot-read"
  },
  "STORAGE_CORRUPT": {
    "params": [
      "path"
    ],
    "fluentId": "error-storage-corrupt"
  },
  "STORAGE_FORMAT_NEWER": {
    "params": [
      "path",
      "format"
    ],
    "fluentId": "error-storage-format-newer"
  },
  "GUARDIAN_PEER_REFUSED": {
    "params": [
      "role",
      "pid"
    ],
    "fluentId": "error-guardian-peer-refused"
  },
  "PROC_START_FAILED": {
    "params": [
      "role",
      "call",
      "os_error"
    ],
    "fluentId": "error-proc-start-failed"
  },
  "PROC_CALL_FAILED": {
    "params": [
      "call",
      "os_error"
    ],
    "fluentId": "error-proc-call-failed"
  },
  "PROC_RESTART_BUDGET_SPENT": {
    "params": [
      "component",
      "restarts",
      "minutes"
    ],
    "fluentId": "error-proc-restart-budget-spent"
  },
  "PROC_NEVER_READY": {
    "params": [
      "component",
      "starts"
    ],
    "fluentId": "error-proc-never-ready"
  },
  "PROC_NOT_ENDING": {
    "params": [
      "component"
    ],
    "fluentId": "error-proc-not-ending"
  },
  "PROC_STAYS_OFF": {
    "params": [
      "component"
    ],
    "fluentId": "error-proc-stays-off"
  },
  "CRASH_CHANNEL_PATH_TOO_LONG": {
    "params": [
      "path",
      "bytes",
      "limit"
    ],
    "fluentId": "error-crash-channel-path-too-long"
  },
  "CRASH_CHANNEL_FAILED": {
    "params": [
      "call",
      "os_error"
    ],
    "fluentId": "error-crash-channel-failed"
  },
  "CRASH_DUMP_FAILED": {
    "params": [
      "role",
      "call",
      "os_error"
    ],
    "fluentId": "error-crash-dump-failed"
  },
  "DIAG_TARGET_NOT_IN_JOB": {
    "params": [
      "pid"
    ],
    "fluentId": "error-diag-target-not-in-job"
  },
  "DIAG_TARGET_MISMATCH": {
    "params": [
      "pid"
    ],
    "fluentId": "error-diag-target-mismatch"
  },
  "DIAG_EXIT_CODE_INVALID": {
    "params": [
      "exit_code"
    ],
    "fluentId": "error-diag-exit-code-invalid"
  },
  "CORE_PEER_REFUSED": {
    "params": [
      "role",
      "pid"
    ],
    "fluentId": "error-core-peer-refused"
  },
  "DOC_COMMAND_INVALID": {
    "params": [
      "op"
    ],
    "fluentId": "error-doc-command-invalid"
  },
  "DOC_TARGET_NOT_FOUND": {
    "params": [
      "target"
    ],
    "fluentId": "error-doc-target-not-found"
  },
  "DOC_TEMPLATE_UNSUPPORTED": {
    "params": [
      "template"
    ],
    "fluentId": "error-doc-template-unsupported"
  },
  "JOURNAL_WRITE_FAILED": {
    "params": [
      "path",
      "os_error"
    ],
    "fluentId": "error-journal-write-failed"
  },
  "JOURNAL_NOT_KEPT": {
    "params": [
      "path",
      "os_error"
    ],
    "fluentId": "error-journal-not-kept"
  },
  "JOURNAL_NOT_REPLAYED": {
    "params": [
      "path",
      "starts",
      "before"
    ],
    "fluentId": "error-journal-not-replayed"
  },
  "EXPORT_PATH_INVALID": {
    "params": [
      "path"
    ],
    "fluentId": "error-export-path-invalid"
  },
  "EXPORT_RANGE_EMPTY": {
    "params": [],
    "fluentId": "error-export-range-empty"
  },
  "EXPORT_FAILED": {
    "params": [],
    "fluentId": "error-export-failed"
  },
  "EXPORT_INTERRUPTED": {
    "params": [
      "path"
    ],
    "fluentId": "error-export-interrupted"
  },
  "EXPORT_LOST": {
    "params": [
      "path"
    ],
    "fluentId": "error-export-lost"
  },
  "STORAGE_CANNOT_WRITE": {
    "params": [
      "path",
      "os_error"
    ],
    "fluentId": "error-storage-cannot-write"
  },
  "EXPORT_FORMAT_UNSUPPORTED": {
    "params": [
      "format",
      "bit_depth",
      "sample_format"
    ],
    "fluentId": "error-export-format-unsupported"
  },
  "EXPORT_TOO_LARGE": {
    "params": [
      "limit_bytes"
    ],
    "fluentId": "error-export-too-large"
  },
  "AUDIO_PEER_REFUSED": {
    "params": [
      "role",
      "pid"
    ],
    "fluentId": "error-audio-peer-refused"
  },
  "AUDIO_OUTPUT_UNAVAILABLE": {
    "params": [],
    "fluentId": "error-audio-output-unavailable"
  },
  "AUDIO_NO_PROJECT": {
    "params": [],
    "fluentId": "error-audio-no-project"
  },
  "AUDIO_CLIP_BEYOND_SOURCE": {
    "params": [
      "path",
      "source_frames"
    ],
    "fluentId": "error-audio-clip-beyond-source"
  },
  "DECODE_CORRUPT": {
    "params": [
      "path"
    ],
    "fluentId": "error-decode-corrupt"
  },
  "DECODE_UNSUPPORTED_FORMAT": {
    "params": [
      "path"
    ],
    "fluentId": "error-decode-unsupported-format"
  },
  "DECODE_RATE_MISMATCH": {
    "params": [
      "path",
      "file_rate_hz",
      "project_rate_hz"
    ],
    "fluentId": "error-decode-rate-mismatch"
  },
  "AUDIO_OUTPUT_OPEN_FAILED": {
    "params": [
      "step",
      "hresult"
    ],
    "fluentId": "error-audio-output-open-failed"
  },
  "AUDIO_OUTPUT_LOST": {
    "params": [
      "hresult"
    ],
    "fluentId": "error-audio-output-lost"
  },
  "AUDIO_CORE_AWAY": {
    "params": [
      "seconds"
    ],
    "fluentId": "error-audio-core-away"
  },
  "AUDIO_RESTARTING": {
    "params": [],
    "fluentId": "error-audio-restarting"
  },
  "AUDIO_LOAD_ENDED": {
    "params": [
      "times"
    ],
    "fluentId": "error-audio-load-ended"
  }
} as const;
export type ErrorCode = keyof typeof errorCodes;
