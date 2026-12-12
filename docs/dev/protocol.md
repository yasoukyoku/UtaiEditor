# Protocol contract 0.1

The source is `protocol/schema/protocol.json`, with protocol major 0 and minor 1.
The protocol error catalogue remains `protocol/schema/error-codes.tsv`. Application
error names and translations retain their existing owner. Protocol and IPC crates
are MIT OR Apache-2.0 and never depend on the application error crate.

Run `python -I -B tools/ci/gen_protocol.py` after an intentional source change.
Run it with `--check` to validate the source, run the audit controls, regenerate in
memory and compare every output byte and the output file set. `--list-candidates`
prints candidate paths and English notes without changing files. The baseline
runs the drift check and prints the candidate inventory as an informational row.
Exit codes are 0 for success, 1 for invalid source or drift, and 2 for an unavailable
input or tool. `--root` selects another tree; `--source` validates an isolated
document without generating. Generation needs Python 3.12 or newer and the
repository's pinned rustfmt; no Python packages or network are needed.

## Schema grammar

The format is a deliberately restricted JSON document, rather than JSON Schema.
Duplicate JSON keys, unknown keys and unsupported constructs are errors. JSON
object insertion order fixes declaration order. Each document has `spdx` equal to
`MIT OR Apache-2.0`, `schemaVersion: 1` and `integerWire: "safeNumber"`.
The required sections are `types`, `methods`, `errors`, `layouts`, `constants`,
`notes` and `apis`. There are no includes, executable expressions or references
to arbitrary filesystem paths. This revision has exactly one source document.

Every definition may carry boolean `candidate` and string `note`. A candidate
requires a nonempty English note describing the evidence that will settle it.
Notes reject Han, kana and private planning identifiers. Candidate notes on
types, fields, methods, constants, layout fields and enum values are retained in
generated comments. The inventory also includes API and behavioral candidates.

`types` maps unique PascalCase names to one of these definitions:

- `{"kind":"object","fields":{...}}`: fields have camelCase names and a required
  string `type`. Optional keys are boolean `optional`, scalar `const`, nonempty
  distinct scalar `choices`, and nonnegative `maxItems` for arrays. A constant
  field cannot also be optional or have choices. Unknown object properties are
  ignored by every wire decoder.
- `{"kind":"enum","values":[...]}`: distinct ASCII string values form a closed
  enum. Boolean `extensible: true` preserves arbitrary string values. Optional
  `annotations` maps declared values to candidate metadata. Role is open.
- `{"kind":"union","variants":[...]}`: variants name distinct objects with one
  required property each. Their property names must be disjoint. Wire decoding
  requires exactly one discriminator property, so probe results cannot contain
  both `value` and `unknown` or `notProbed`. Untagged Rust storage preserves the
  draft's external object representation.

Primitive types are `string`, `bool`, `u8`, `u16`, `u32`, `i32`, `i64`, `u64`,
`f32`, `f64`, `decimal`, `runId`, `jsonMap` and `JsonValue`. A named type is a
reference. Appending `[]` makes an array; `map:T` makes a string-keyed map.
Containers take a scalar or named type; nested container expressions require a
named object wrapper rather than ambiguous array/map binding.
Numeric arrays and bulk binary declarations are forbidden outside the clock
layout, including within nested maps and arrays. Recursive named definitions and
names that collide after Rust conversion are rejected. Constraints apply only
to supported primitive scalars. `decimal` is an unsigned decimal string; `runId`
is exactly 32 lowercase hexadecimal digits. UUID and RFC 3339 semantics remain
application boundary checks; strings are not silently normalized.

`methods` is an ordered array of unique definitions with `name`, `params`,
`result`, boolean `notification`, nonempty `route` and boolean `diagnostic`.
Names have two dot-separated camelCase segments. Params name an object; result
names a type for a request and is null for a notification. A request's result
travels in a response with the same JSON-RPC id. There is no separate result
method name. Generated Rust marker types pair Params and Result; TypeScript's
mapped MethodTable gives request and notification names and associated types,
and its METHOD_TYPES gives the type names to the validators at run time;
Python's METHODS maps names to generated standard-library types.

`errors` has application `value`, the five standard JSON-RPC codes, `mapping`
with `message: "englishDetail"` and `data: "ErrorObject"`, and `protocol`, an
ordered array of string names matching the owned TSV. No second application
error number catalogue is introduced. `constants` maps camelCase names to a
`value` (string or nonnegative safe integer) plus metadata. `notes` contains
named behavioral candidates. `apis` describes the six supported shell interface
kinds and references their generated methods; arbitrary interface syntax is
unsupported. It emits declarations for ShellBridge, ClockReader, QpcMapper,
WindowBridge, AuditionBridge and DiagBridge, without implementations. The parts
that both shells share are in `ui/src/bridge`: the clock record reader, the QPC
mapping and the JSON-RPC client. A shell adapter adds the message port and the
source of the clock records.

`layouts` contains the little-endian, 128-byte ClockRecord. Each field has name,
type, offset and bytes, with an optional scalar const. Supported storage types
are ascii4, u8, u16, u32, i32, i64, f32 and f64. Offsets must be contiguous,
storage sizes must match, totals must equal recordBytes and every eight-byte
field must be eight-byte aligned. Named states, flags (bit positions) and hold
reasons are integer maps. The supported CRC is CRC-32/IEEE, reflected polynomial
0xedb88320, initial and final XOR 0xffffffff. End-exclusive ranges are [0,8) and
[12,120), excluding the two sequence fields and checksum. Sentinel positions and
values are validated. General binary layouts and journal byte codecs are not
implemented by this revision; journal record metadata is a candidate object.

The audit's three checked-in mutation fixtures introduce a numeric sample
array, an unaligned i64 and a private planning identifier in an English note.
Each must be rejected. Open diagnostic JSON, strings and file references can
still conceal arbitrary content; structural auditing is not semantic proof that
an application cannot misuse an opaque diagnostic field.

## Wire and transport behavior

JSON-RPC 2.0 UTF-8 bodies use `Content-Length: N\r\n\r\n` framing. Protocol and
heartbeats never travel on stdout or stderr. `Transport` is a blocking Read +
Write + Send byte stream; MemoryTransport supplies independent duplex pairs,
partial reads and half-close behavior. A later Windows adapter supplies named
pipes. Decoder consumes arbitrary chunks, bounds headers to 8192 bytes, detects
malformed and duplicate length headers and detects incomplete headers or bodies
at EOF. A malformed header reports IPC_FRAME_MALFORMED; resynchronization after
an untrustworthy length is the transport owner's policy. A valid oversized
length reports IPC_MESSAGE_TOO_LARGE immediately, streams past the entire body
without buffering it, and accepts the next frame on the same connection.

The candidate binary clock media type is `application/x-utai-clock`; it requires
exactly 128 bytes and a valid clock snapshot. Missing type means JSON; explicit
application/json and the LSP JSON content type are accepted. Other media types
are errors. A clock snapshot presented as JSON is rejected. Binary clock frames
use the same decoder but have no JSON-RPC method or envelope.

All declared 64-bit JSON integers are numbers within -(2^53-1)..(2^53-1), with
the additional unsigned bound where appropriate. Rust serde field adapters,
generated wire validators, Python and TypeScript encoders and decoders reject
values outside that range with IPC_FRAME_MALFORMED. Floating values must be
finite; integral floating values also obey the safe range. Strings and object keys
carry no unpaired surrogate. A free JSON value (JsonValue) has at most 100 nested containers, because the Rust
decoder stops at 128 for the whole message and then cannot name the request it belongs to. FILETIME fields are
explicit decimal strings. Native binary clock i64 fields keep their full width.
Optional fields decode null as absent and encode omission; required fields
reject null. Known fields are projected recursively and ignored fields counted.
Use generated runtime encode/decode or the typed IPC APIs as wire boundaries;
raw language types alone do not enforce all field constraints.

ErrorObject carries a string code, parameter object and English diagnostic
detail. User-visible text comes from the existing message catalogues. The
candidate application JSON-RPC error code is 1; protocol errors use -32700,
-32600, -32601, -32602 or -32603. In both cases message equals englishDetail and
data is the complete ErrorObject. Unknown requests receive -32601 with a
protocol-owned IPC_FRAME_MALFORMED object because the table has no separate
unknown-method string code. Error responses without a correlatable request id
have the required JSON-RPC null id. This is an envelope requirement, separate
from optional data-field omission.
Endpoint queues standard parse, invalid-request and invalid-params responses for
invalid requests. Invalid notifications and responses only produce diagnostics,
preventing error-response loops. Batch arrays are outside this contract revision.

Endpoint uses generated method constants for dispatch, validates params and
correlated results, rejects duplicate outstanding ids and unsolicited replies,
and counts ignored envelope and nested payload fields. Unknown notifications
are ignored with a first-occurrence flag per method per connection, allowing
the host to log each once. `Event::Reply` is an automatic response that the
host writes with send_reply; an oversized body also queues the generated protocol
error notification. ProtocolError is a coded diagnostic for the host.
The host remains responsible for logging, displaying errors, scheduling polling
and closing refused or timed-out connections.

Handshake exchanges generated hello request/result structures. Client sends
first; server adds runId. An injectable monotonic millisecond clock enforces
5000 ms, including equality at the deadline. A major mismatch refuses the
handshake with PROTOCOL_VERSION_MISMATCH. Minor differences negotiate the lower
minor and intersect capabilities. Required missing capabilities are returned
as PROTOCOL_CAPABILITY_MISSING diagnostics while the compatible session reaches
Ready; operations requiring those capabilities must stay disabled. Both peers
advertise their receive limit and negotiation selects the smaller limit. Apply
that limit when constructing the connection's Endpoint.

Stats count received and successfully sent serialized JSON body bytes, excluding
framing headers. Requests and their correlated responses share the method row.
Each row records msgsIn, bytesIn, msgsOut, bytesOut and largest body in either
direction, with sinceQpc set by the host. The generated stats method returns a
snapshot including its incoming request; its response is counted when sent.
Unknown method traffic is counted under its actual name. Binary clock traffic
is separate: whether it belongs in the control-flow budget remains a candidate.
Shell relays must count both their renderer hop and pipe hop. On the renderer
hop, messages are whole strings without framing. The window's client
(`ui/src/bridge/rpcClient.ts`) checks the UTF-8 size and the types of what it
sends and of what it receives, and ends every request: with a result, with a
coded error or with IPC_TIMEOUT, by default after heartbeatTimeoutMs. A request
that reaches its time limit before it has left the window is withdrawn. One that
has left may still be carried out, so after IPC_TIMEOUT the caller does not know
whether the command took effect and has to ask for the state before it repeats a
command. The shell checks what it receives from a window as well.

## Contract behavior by subsystem

Guardian creates server endpoints before spawning suspended children, places
them in the top-level Job before resume, and drains their stdio on dedicated
threads. Candidate pipe names use a random 128-bit runId and guardian, core,
audio and audio-clock suffixes. Guardian accepts core, audio, shell, probe and
test clients; core accepts shell and probe; audio accepts core and optionally
shell, with a dedicated shell-only clock path. Current-user ACLs, local-only
clients, first-instance exclusivity and second-instance policy need transport
measurements. Child configuration comes from UTAI_RUN_ID, UTAI_ROLE,
UTAI_INSTANCE, UTAI_PIPE_GUARDIAN, UTAI_PIPE_CORE, UTAI_PIPE_AUDIO, UTAI_APP_ROOT,
UTAI_DATA_ROOT, UTAI_LOG_DIR, UTAI_PARENT_PID, UTAI_DIAG and UTAI_CRASH_SOCKET.
TEMP and TMP point to data/temp. The crash socket uses a short ASCII path in
data/temp, at most 107 UTF-8 bytes; an invalid path is reported and logged and
children are recorded as having no crash channel. Dumps still use logs/crash.

Lifecycle is Spawned, InJob, Running, Ready, ShuttingDown, Ended. Readiness means
core replay complete, audio opened or reported its device, and shell pin checks
passed with its primary window created. Its candidate limit is 30 seconds.
Shutdown carries reason and deadlineMs; a clean child sends done and exits 0.
The five end classes are clean exit, Python error, native crash, hang and silent
exit. Structured Rust errors and other nonzero exits need measured policy.
Reserved customer exit values and the initial three restarts per 300 seconds
are named constants. Backoff uses named delay steps instead of forbidden numeric
arrays. Exhaustion reports the application's restart-budget code.

Core owns long tasks with identity, progress, cancellation and a terminal state.
Worker diagnostics include exit decoding, log tail and optional dump. Updates
are limited to 10 Hz; UI changes at most once per second. Import remains a
candidate task kind. Cooperative cancellation followed by deadline termination,
and failed versus lost classification, need supervision measurements. Guardian
can start and kill workers using pid plus processStartTime, with explicit args,
environment and nested-Job choice. Diagnostic kill requires an explicit exit
code until measurements establish a default, and must verify identity and Job
membership on the same held process handle. It never kills by pid alone.

Core restart replays durable commands, describes audio and reconciles transport
and exports. Whether exports continue under new ownership remains open. The
candidate commit acknowledgement follows a durable journal flush. Journal
records carry length, sequence and CRC before generated command JSON. Torn-tail
truncation versus quarantining a copy remains open; interior corruption and
sequence gaps are corruption, and unreadable files remain a separate error.
Append failure reports the existing journal error. No journal reader is part of
this IPC crate.

The UI reaches core through a ShellBridge and the shell's pipe relay. A rebuilt
window refetches state. Snapshot/range queries page large document data; edits
have client sequence and durable revision acknowledgements. Settings live under
config and use atomic writes. Logs are read from disk by offset. Exports are core
tasks. Transport and audition have identical types whether core relays them or
audio.direct is negotiated. The initial integration uses core. Popup creation
requests the shell main process to create a top-level window; renderer window.open
is refused. Shell-specific adapters stay outside the shared UI. Audition
keep-alive belongs to the main process and stops when its renderer dies.

QPC synchronization is a normal shell request and counts as traffic. Estimate
offset using the shortest round trip and resynchronize at startup, after window
recreation and after wake. QpcMapper converts performance.now to QPC; timing
precision and error require shell measurements. Diagnostic per-frame hooks and
timestamp logs stay behind diagnostics.

Guardian alone launches the shell. Pin-check notifications report loaded and
bundled versions, module paths where available, user-data and crash folders,
policies and errors. Refusal never falls back to an installed runtime. Renderer
failure is distinct from main-shell failure. A main-shell failure leaves audio
and export running while guardian reports it and restarts UI. Runtime environment
cleanup, ACL checks, fatal refusal classification, report-window presentation,
dump placement and shutdown ordering remain shell integration responsibilities.

Audio opens files itself and never receives blocks of PCM from core. Loading a
project replaces all prior voices. Graph includes tracks and clips and reserved
empty bus, send and insert arrays. Source paths do not imply sample conversion.
Edits take effect at block boundaries and become audible within two blocks.
Transport commands use a serial sequence queue; an earlier play cannot follow
a later stop. Preview is latest-owner-wins. Audition uses an immediate bus,
with keep-alive and release timing still candidates. Offline exports use the
same renderer, write a temporary sibling file, and rename only after success.
Formats, bit depth, range and metronome inclusion are explicit. Progress is in
rendered frames; injected timing delays must not change output bits. Audio death
fails exports, silences held audition and restarts stopped at the last published
position with a new epoch; cleanup owner and notification path remain candidates.
Import decodes once to RF64/W64 intermediate storage using atomic writes.

Device selection reports default or explicit endpoint, mix format and Bluetooth
status. Device changes are reported within one second. Service restart and
session-logoff resume policy remain open. Counters and batched glitch events
publish at 10 Hz when changed. Device threads only write preallocated event rings,
never allocate or log, and count dropped events instead of blocking. Peaks and
products travel by content hash and file reference. The tile URI scheme refuses
audio content types and PCM-sized bodies; CSP and scheme origin are shell work.

Candidate heartbeats are 1 second, with 10-second deadlines for core, audio and
shell and 30 seconds for workers. Core sends from dispatch, shell from its event
loop, workers from a dedicated thread. Audio compares a nonblocking control-loop
sender against a liveness thread observing control progress; neither uses the
device thread. Device recovery and resume rebuild advertise busy deadlines
covering the 10-second operation limit plus a measured margin. Suspend freezes
deadlines; resume restarts them with a measured grace period. An unbiased clock
is a second guard against sleep accounting, with Modern Standby still to measure.
The initial low-traffic guardian connection carries heartbeats. Third-party
executables may have role-specific liveness policies without heartbeats.

Diagnostics require both a compile-time feature and runtime opt-in; release
availability needs review. Fault enum covers real-process audio, core, shell,
probe and generic faults. Test-child command-line modes separately cover loader
failure, native failures, busy loops, held locks, long calls, stdout flooding,
grandchildren and clock writing. This contract defines their names, not injectors.

Each process writes English rolling logs from startup. Candidate JSONL keys are
t, lvl, role, pid, tid, run, evt, msg, f and optional code, task, qpc. Timestamps
carry local UTC offset and milliseconds. Candidate rotation is 16 MiB; retention,
stdio placement, run sentinels and shell logging route need measurements. Raw
device/path values versus escaped non-ASCII values remain a logging choice.
Dump sidecars carry identity, exit decoding, trigger, log tail and size; caps,
retention and dump flags remain open. Dumps may contain sensitive application
data and stay within the project's controlled storage.

Clock snapshots use the source's exact layout and CRC. Writer stores seqBegin,
then a release fence, payload and checksum, then seqEnd with release ordering.
A mapped-memory reader must read seqEnd separately first, capture the payload,
then read seqBegin separately last; validate magic, version, size, equal sequence
and CRC. Retry at most three times and retain the last good snapshot. The
generated snapshot codec does not implement shared-memory publication or claim
memory-ordering guarantees; the TypeScript reader is `ui/src/bridge/clockReader.ts`.
Playback extrapolates anchorTimelineFrame + (nowQpc-anchorQpc)/qpcFrequency*rate.
Meter ranges identify the heard block. Shared-buffer writable mapping versus
copying, raw binary Channel support, native mapping versus dedicated pipe,
stalled-publisher detection and ownership of restarting/down states need shell
measurements. The selected candidate transport here is the dedicated binary
pipe; shell repeats to each window at 20 Hz. Multichannel meters wait for a later
layout. A second live writer must never modify the same seqlock record.

Device persistence uses PCI ids, bus location and architecture, with runtime LUID
and ordinal mappings rebuilt each run. Software adapters are skipped and shadow
copies resolve to physical devices. Probed values explicitly distinguish value,
unknown with code/HRESULT, and unsupported-system notProbed for Windows ML EPs.
Capability keys include device, cpu/dml/cuda13 lane, model hash and fp32/fp16;
fp32 is the default. Sacrificial probes measure zero and tiny input tiers and
report actual device, lane, versions, nonfinite counts and reason. Worker device
masks are explicit and inherited masks removed. Registry order determines short
GPU names; cache invalidation, unreadable driver/architecture policy, storage
paths and model choice remain candidates. Automatic best-device selection is
outside this contract revision.

Hardware usage subscriptions are per visible window at 1000 or 5000 ms. Sampling
runs only with a subscriber and stops when hidden or disabled. UI averages the
last second, shows the busiest engine, and applies dead zones and hysteresis.
Unavailable per-process portions are omitted rather than replaced by zero.
The application share covers all its workers. Sampler placement, source APIs and
complete Job membership need measurements. Candidates are guardian process list,
querying the sampler's direct Job, or a short-lived duplicated handle. No process
except guardian may keep the top-level Job handle: that would defeat kill-on-close.

## Vectors and validation

`crates/utai-ipc/tests/conformance.rs` is the Rust vector writer. Set
UTAI_WRITE_VECTORS=1 only for intentional regeneration, then run its conformance
test. Normal tests compare every byte and JSON expectation against the writer
and decode at multiple chunk widths. The checked-in vectors cover good/torn/CRC/
magic clock snapshots, normal/malformed/oversized/truncated framing and good/
wrong-type/short/long clock frames. Python independently decodes clock vectors
using struct and zlib. A schema edit without regeneration must fail the drift
control. Strict TypeScript compilation, Rust formatting, Clippy, workspace tests
and the full baseline are required before accepting a contract change.

Every future contract revision increments protocol.minor. Candidate changes are
reviewed between implementation batches, regenerated and checked by the same
suite; compatibility choices require measured evidence and an ADR update.
