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
  }
} as const;
export type ErrorCode = keyof typeof errorCodes;
