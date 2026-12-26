# Protocol contract 0.28

The source is `protocol/schema/protocol.json`, with protocol major 0 and minor 28.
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
mapping, the JSON-RPC client, and the bridge that joins them. A part of the page that
begins to listen gets at once what the shell told the page at its start ("Relays" below),
in its last state. A shell adapter adds the message port and the source of the clock
records.

`layouts` contains the little-endian, 128-byte ClockRecord. Each field has name,
type, offset and bytes, with an optional scalar const. Supported storage types
are ascii4, u8, u16, u32, i32, i64, f32 and f64. Offsets must be contiguous,
storage sizes must match, totals must equal recordBytes and every eight-byte
field must be eight-byte aligned. Named states, flags (bit positions) and hold
reasons are integer maps. A record in the state `held` names its hold reason: each one but
`none` stands for the error code of the same name, which `hold.error` of
`transport.stateChanged` has with its parameters. The supported CRC is CRC-32/IEEE, reflected polynomial
0xedb88320, initial and final XOR 0xffffffff. End-exclusive ranges are [0,8) and
[12,120), excluding the two sequence fields and checksum. Sentinel positions and
values are validated. General binary layouts are not implemented by this revision.
The command journal is no part of the contract: only core reads and writes that file, and
its format has a number of its own ([core.md](core.md#the-command-journal)).

The audit's three checked-in mutation fixtures introduce a numeric sample
array, an unaligned i64 and a private planning identifier in an English note.
Each must be rejected. Open diagnostic JSON, strings and file references can
still conceal arbitrary content; structural auditing is not semantic proof that
an application cannot misuse an opaque diagnostic field.

## Wire and transport behavior

JSON-RPC 2.0 UTF-8 bodies use `Content-Length: N\r\n\r\n` framing. Protocol and
heartbeats never travel on stdout or stderr. Transport splits a duplex stream
into DeadlineRead, DeadlineWrite and a thread-safe Close signal, with an optional
peer process id and the monotonic time at which the stream was created. The
traits carry no Windows types. Reads and complete-frame writes accept absolute
monotonic deadlines. A write that fails may leave part of its frame in the stream,
but it never closes the transport itself: its caller writes nothing more and
closes it after recording why the stream ends, so that the read this close
releases cannot report a reason of its own first. A closer cancels operations independently of the lifetime of
the pipe handle; its clones never keep that handle open. MemoryTransport has the
same split, deadline, cancellation and final-byte behavior,
with bounded byte buffers (64 KiB per direction by default, configurable for tests).
Writes advance in parts as the peer reads. After a write cut off by its deadline or
by a close, the two transports differ in how much of it the peer still receives. In
memory the peer also reads what the buffer had already taken, up to its capacity,
and so sees a truncated frame at the end. On a pipe Windows drops the unread rest of
the cancelled write: the peer keeps only what it had read before, and a peer that
had not begun that frame sees a clean end between frames. The std Read and Write
implementations of MemoryTransport, which the runner does not use, report a local
close as ConnectionAborted instead of Interrupted, because std helpers such as
read_exact and write_all retry Interrupted; a peer's end stays BrokenPipe or end of
stream. MemoryTransport also supports a write half-close for
transport tests; the runner never uses that operation. Decoder consumes arbitrary
chunks, bounds a header to 8192 bytes with its final CRLFCRLF, detects
malformed headers and duplicate length or content-type lines, and detects
incomplete headers or bodies at EOF. A length of 0 is a complete empty frame; the
endpoint answers its empty body at once with -32700, like any body that is not
JSON. A malformed or oversized header, a header without a usable length, or a
length above 2^32-1 reports a fatal IPC_FRAME_MALFORMED. FramingError exposes its
fatal flag, ErrorObject and body length (zero for a broken header). After a fatal
error the decoder yields nothing more
and EOF succeeds. A valid oversized length up to 2^32-1 reports
IPC_MESSAGE_TOO_LARGE immediately, streams past the entire body without buffering
it, and accepts the next frame. Unsupported content types and malformed bodies
are also recoverable. EOF inside an unfinished frame remains IPC_FRAME_MALFORMED.

The candidate binary clock media type is `application/x-utai-clock`; it requires
exactly 128 bytes and a valid clock snapshot. Missing type means JSON; explicit
application/json and the LSP JSON content type are accepted. Other media types
are errors. A clock snapshot presented as JSON is rejected. Binary clock frames
use the same decoder but have no JSON-RPC method or envelope.

All declared 64-bit JSON integers are numbers within -(2^53-1)..(2^53-1), with
the additional unsigned bound where appropriate. Rust serde field adapters,
generated wire validators, Python and TypeScript encoders and decoders reject
values outside that range with IPC_FRAME_MALFORMED. Floating values must be
finite; integral floating values also obey the safe range. A double arrives as the
one that was sent: its text names no other double, and every reader takes the
double nearest to it, which serde_json does only with its feature float_roundtrip.
Strings and object keys carry no unpaired surrogate. A free JSON value (JsonValue) has at most 100 nested containers, because the Rust
decoder stops at 128 for the whole message and then cannot name the request it belongs to. FILETIME fields are
explicit decimal strings. Native binary clock i64 fields keep their full width.
Optional fields decode null as absent and encode omission; required fields
reject null. Known fields are projected recursively and ignored fields counted.
Use generated runtime encode/decode or the typed IPC APIs as wire boundaries;
raw language types alone do not enforce all field constraints.

ErrorObject carries a string code, parameter object and English diagnostic
detail. User-visible text comes from the existing message catalogues.
`JobMembers` carries `members: JobMember[]` and `skipped: JobMemberSkip[]`.
Each member includes pid, decimal creation FILETIME, both membership flags,
optional basename-only `imageName`, optional `privateBytes` and required
`errors: ErrorObject[]`. Each skipped identity carries pid and one `error`.
Query failures leave optional values absent; they never silently drop a member.
The generated Rust ERROR_PARAMETERS table lists the declared parameters of every
protocol code. Locally created errors have exactly those parameters. Component
names identify the peer for received malformed data, negotiation, timeouts,
connection failures and peer loss; local API mistakes and unknown-method replies
identify the local process. Size, timeout and Win32 error parameters are numbers.
Endpoint takes the local role and an optional expected peer role, and uses that
expectation, or unknown, until it adopts a role. Only the first frame it decodes
can give the peer its role, as only that frame can complete a handshake: a valid
session.hello request on a side that has not sent its own hello, or the result of
its own hello. It adopts the stated open role, including an unrecognized role or
a major version later refused, and subsequent frames use it even in the same
chunk, so the same bytes give the same errors however they are split. Any other
valid session.hello request whose id is not open already is answered with -32600
and IPC_FRAME_MALFORMED naming the peer's role, reported to the host as a
diagnostic and never delivered as a message (a hello with invalid params gets the
-32602 of any invalid request, one with an open id only the duplicate-id
diagnostic), so a peer cannot claim a role that the host did not check. Role acceptance remains a host decision. Envelope codec
functions and Decoder also take an explicit origin role for their diagnostics.
Endpoint.send_error requires every declared parameter for a known protocol code;
a rejected error leaves the incoming request answerable. Extra parameters and
unknown codes are preserved. Received error objects and embedded payload errors
retain the sender's parameters without reinterpretation. The candidate application JSON-RPC error code is 1; protocol errors use -32700,
-32600, -32601, -32602 or -32603. In both cases message equals englishDetail and
data is the complete ErrorObject. Unknown requests receive -32601 with
IPC_METHOD_NOT_FOUND naming the responding local role and the method. Error
responses without a correlatable request id
have the required JSON-RPC null id. This is an envelope requirement, separate
from optional data-field omission.
Endpoint queues standard parse, invalid-request and invalid-params responses for
invalid requests. Invalid notifications and responses only produce diagnostics,
preventing error-response loops. Batch arrays are outside this contract revision.

Endpoint uses generated method constants for dispatch, validates params and
correlated results, rejects duplicate outstanding ids and unsolicited replies,
and counts ignored envelope and nested payload fields. Unknown notifications
are ignored with a first-occurrence flag. It is set once for each method name
that the endpoint keeps, at most MAX_UNKNOWN_METHODS (32) names of at most
MAX_METHOD_NAME_BYTES (128) bytes each, and once more for the first name it does
not keep, so a host that logs flagged notifications logs a bounded number of
lines. A request id is kept until the request is answered; after that the peer
may use it again. A string id longer
than MAX_REQUEST_ID_BYTES (256 bytes; the runner and the window's client use
numbers, a UUID has 36 characters) refuses the request with -32600, a null id and
IPC_FRAME_MALFORMED, and an outbound request with such an id fails locally.
Connection releases the id of a request whose automatic reply it gives up.
With a standalone Endpoint, Event::Reply is an automatic
response encoded through send_reply, or through send_reply_or_replace, which
applies the rule of Connection: an answer too large for the peer is replaced by a
-32603 error response carrying the size error, and a request whose answer cannot
be sent is released. The shell's page hop uses it. Connection queues these replies
itself.
An oversized body also queues the generated protocol-error notification. ProtocolError is a coded diagnostic for the host.
Connection owns the handshake, reader thread, writer thread and connection end.
The host remains responsible for logging, displaying errors and service work.

Endpoint parses each received body once and decodes the parsed value without
copying it. The encoder checks an envelope in place by the decoder's rules
(number range, at most 127 nested containers including the envelope, method and
direction, params, id length, error mapping), projects request and notification
params and serializes the body once. Both run under the connection's lock, so the size and
shape of a message decide how long the other senders and the event taker of that
connection wait. A doc.getRange answer of about 1 MB with 14000 items took about
35 ms to send and 30 ms to feed in a release build; most of it is the projection
of typed params and results, which copies every field it keeps.

Handshake exchanges generated hello request/result structures. Client sends
first; server adds runId. An injectable monotonic millisecond clock enforces
5000 ms, including equality at the deadline. Handshake::new starts the limit at
the clock's current reading; Handshake::started_at takes an earlier start, such
as the creation of the stream. A major mismatch refuses the
handshake with PROTOCOL_VERSION_MISMATCH. Minor differences negotiate the lower
minor and intersect capabilities. Required missing capabilities are returned
as PROTOCOL_CAPABILITY_MISSING diagnostics while the compatible session reaches
Ready; operations requiring those capabilities must stay disabled. Both peers
advertise their receive limit and negotiation selects the smaller send limit.
One Endpoint lives from the first byte to the last. Only its send limit drops;
its decoder retains the locally announced receive limit. A complete frame directly
after the hello result is therefore retained, including in the same read.

Connection starts the handshake on its reader thread, outside the listener's accept
loop. Its single 5-second monotonic deadline starts when the stream exists, for
the reads, the writes and the final check alike; a trickling peer cannot extend
it, and a connection constructed late has only the rest of it. A debug build has
90 seconds (`HANDSHAKE_LIMIT`), because the tests run one and a busy machine must not
decide them; a test of this limit sets it in `ConnectionOptions`. The server validates params, checks the major
version, runs the host's check function with the complete hello and transport pid,
checks the deadline again and answers. The check cannot be interrupted and must
return promptly; close waits for it even beyond the usual close limit. A check
that panics refuses the hello like a returned error, with IPC_FRAME_MALFORMED
naming the local role. A client
may require an expected RunId. Refused hellos carry their coded reason to both
sides, including invalid-params responses and protocol-error notifications.
The hello result is never replaced by an error response: when it exceeds the
smaller of the server's own maximum and the maximum its client announced, the
server refuses the hello with that IPC_MESSAGE_TOO_LARGE
in a -32603 error response, and both sides end with it.
Readiness is available through wait_ready and as the first event, with complete
peer hello, negotiated values, missing capabilities and optional transport pid.
No message of a peer whose handshake did not complete reaches the host. After a
refused hello, or a fatal framing error before Ready, the host gets only
ProtocolError diagnostics and the final event; the peer's other messages, also
those decoded from the same read behind its hello, are discarded and counted
with the discarded events, and no automatic reply is sent for them.

The writer consumes a FIFO queue. Its byte accounting uses serialized JSON body
bytes, as maxMessageBytes and method counters do; framing headers have a bounded
additional size. The default bound is four times the local maximum. Encoding,
accounting and queue insertion share one lock. Host senders take FIFO turns and
wait without holding the lock. A turn requires room for one current maximum-size
message or an empty queue. NoWait, an absolute deadline and UntilEnd select the
queue wait policy; NoRoom changes neither request registration nor counters.
Host sends wait for readiness under the same policy. Request ids are allocated
separately, without waiting for queue room, so a host can register its waiting
caller before sending.

Only an actual frame write has a timeout (10 seconds by default). Time spent in a
sender line is not a write timeout. Before Ready a write is bounded by the earlier
of the write timeout and the handshake deadline, and IPC_TIMEOUT names the limit
that expired. A write timeout too long to add to the current time, such as
Duration::MAX, means no deadline. Automatic stats, unknown-method and protocol
replies enter the same queue without waiting, using a reserve of one negotiated
maximum body. Exhausting that reserve ends the connection with IPC_TIMEOUT and
the write-timeout parameter: the peer asks faster than it reads. An oversized
automatic response, other than the hello result, is replaced by -32603 with IPC_MESSAGE_TOO_LARGE; if even the
replacement exceeds the send limit the host receives that diagnostic.

The reader delivers through a queue bounded by count and serialized bytes (1024
events and four local maximum bodies by default). An empty queue accepts any one
event. It waits when full and counts those waits. It cannot discover a peer close
until the host makes room. The reader never writes or waits for outbound room.
A host thread taking events must likewise send with NoWait; waiting there can
stall both peers until a write timeout. Move sends that may wait to another thread.

There is exactly one final event, after all queued events, in a separate slot
outside the inbound bounds. EndReason distinguishes local close, peer close
between frames, truncation, I/O failure, fatal framing, timeout and refusal. Each
nonlocal reason carries an ErrorObject. Already-decoded events survive a nonlocal
end beyond the queue bounds. Fatal framing is acted on immediately, so a full
inbound queue and idle host cannot delay the last protocol-error notification.
A BrokenPipe write ends only sending: queued frames are dropped and senders get
IPC_PEER_GONE, while the reader continues to deliver the peer's final messages.

A fatal framing error or refused hello stops reads and new sends, and gives the
writer at most one second for its last reply before closing. The original reason
survives failure to deliver that reply. A timed-out or failed write decides its
reason before the runner closes the transport, so a write timeout ends the
connection and every waiting sender with IPC_TIMEOUT also while the reader is
blocked in a read. close(drain) stops new sends immediately,
retains a local-close reason unless an end was already decided, and drains for at
most the supplied duration before closing and joining both threads; a drain too
long to add to the current time, such as Duration::MAX, waits until the writer
has emptied the queue or a write has failed. During that
time the reader keeps draining; it discards and counts events that find no room,
and produces no automatic replies. A fatal framing error that arrives during a
close is reported once; the reader then reads on and discards the bytes without
decoding them. Close returns the number of queued, active or
previously dropped frames that did not completely reach the transport. Repeated
calls wait for the first and return the same count; the first records its count
on every path. Dropping closes without a
drain. Supported transports release blocked operations promptly, so close takes
at most the drain plus one second, except for an uninterruptible host check.
Simultaneous closes may leave unsent frames on the side that finishes later;
confirm any message that must arrive before closing.

A runner thread that panics ends the connection in a guard as it unwinds: unless
an end was already decided, the reason is an I/O failure with IPC_PEER_GONE naming
the peer and a detail that names the thread. The guard releases the final event
or the writer's drain, wakes every waiter and closes the transport, and the
connection's panicked_threads counter records it. Close and Drop join such a
thread without panicking again. A poisoned state lock is taken over, because no
update of the queues and counters can be interrupted half-way.

Stats count received and successfully queued serialized JSON body bytes, excluding
framing headers. Requests and their correlated responses share the method row.
Each row records msgsIn, bytesIn, msgsOut, bytesOut and largest body in either
direction. A Connection sets sinceQpc when it starts; a host that drives Endpoint
itself passes it in. The generated stats method returns a
snapshot including its incoming request; its response is counted when queued.
Unknown method traffic is counted under its actual name for the names the
endpoint keeps (see unknown notifications above). Longer names, names that begin
with `<` and every new name after those share the row `<unknown>`; messages
without a usable method name share `<protocol>`. The table, and with it every
session.stats answer, therefore stays bounded whatever the peer sends. Binary clock traffic
is separate in `session.stats`. `Connection::link_report` additionally counts
every received frame without an incoming stats row in `uncountedFrames` and
`uncountedBytes`: clock records, invalid notifications and answers, unmatched
answers and errors, framing diagnostics and unfinished frames when the reader
ends. Body bytes exclude framing; unfinished frames use body bytes received so
far, or zero for a partial header. An empty header adds nothing. Oversized frames
use their announced length once, even if cut off, and broken headers use zero.
Its other fields are `stats`, `unsentFrames`, `inboundWaits`, `discardedEvents`
and `panickedThreads`. Outbound stats include queued frames that never fully
left, identified by `unsentFrames`. When `panickedThreads` is not 0, received
frames may be missing from every count. These counts are final only after the link
has ended and `close` returned. Guardian, core, audio and the shell log each
admitted Ready link's final report as `link.stats` (see their documents).
Shell relays must count both their renderer hop and pipe hop. On the renderer
hop, messages are whole strings without framing. The window's client
(`ui/src/bridge/rpcClient.ts`) checks the UTF-8 size and the types of what it
sends and of what it receives, and ends every request: with a result, with a
coded error or with IPC_TIMEOUT, by default after heartbeatTimeoutMs. A request
that reaches its time limit before it has left the window is withdrawn. One that
has left may still be carried out, so after IPC_TIMEOUT the caller does not know
whether the command took effect and has to ask for the state before it repeats a
command. The shell checks what it receives from a window as well.

Relays. A shell's main process is one client of core for all of its windows, and
both shells behave alike in what a window can see. A window's request for core
goes on under an id of the shell's own; core's answer comes back under the
window's id, and core's error objects pass unchanged. Core's notifications whose
route ends at ui, and task.updated, go to the current page of every window in
the order in which core sent them; a page gets them from its first message on,
and a window that has no page at that moment (between two loads) misses them,
which the shell counts. `shell.coreLink` is the shell's own: while core is away
nobody else can tell a window. A page gets it with its first message and then
whenever it changes: `starting` before the first link, `up`, and `away` after a
link has ended, or once the guardian has said that core stays off. While the link is
up, a page that starts also gets what this core has last said of audio, since core
repeats it for nobody: the last
`engine.status` and the last `transport.stateChanged`. No status makes the
transport an old one: when audio ends, core tells the windows where it stands,
and nothing more of it until that changes ([core.md](core.md), "While audio is
away"). Without a link, `error` is the last cause, if there was one; when core stays
off it is the error of core's `proc.ended`, whatever the link meets after that. Only
`error` tells a link that will never come, because core stays off, none is configured or
the shell's own link code failed, from one that is on its way. The notice comes before the
answers to which the change leads. `shell.windowLost` is the shell's own too: the
page of the main window gets it once for each other window that the shell has
closed or could not open again ([shell.md](shell.md#a-window-without-its-page)).
While the link to core is not up,
a request waits for it `coreAwayMs` (5000 ms; the shell looks at the next
message of the link or of a window, about every 250 ms while its main
thread is free) and then ends with IPC_PEER_GONE; when the last attempt met a
cause that the next one would meet too (another protocol version, a missing
capability, a peer that is not core or is of another run, a pipe of another
owner), or core stays off, it ends at once with that cause's own error, and with no link
configured at all it ends at once with IPC_PEER_GONE. A window's notifications for core
wait with its requests, in the order the window sent them, and go when the link
is up; one that is not sent is logged, since a notification has no answer. A
message that did not go out because the connection has just ended waits in the
same way, in its place among the others. When a connection ends, each request
sent on it ends with IPC_PEER_GONE whose detail says that it may have been
carried out. The one exception is the last `stop` or `pause` of
`transport.command` without an answer, from whichever window, unless a `play`
was sent after it: the user wants silence, and a second one changes at most the
position, which a second `stop` takes back if the user has moved it since. It
waits for the next link like a new request, before all others, and its
window hears nothing until that core answers it or the time is over; then
too the detail says that it may have been carried out. That time ends at the
latest `heartbeatTimeoutMs` after the shell got the request, when the window has
given it up and told the user so: from then on it is not sent again. A `play` is
never sent again. A request that core never got ends with a detail that starts
with "not sent", with the permanent cause's own error, or with the error of the
shell's refusal of it (a message that its method's type does not take). A request that
finds no room in the queue to core within 100 ms ends with IPC_TIMEOUT
{timeout_ms: 100}; the requests that one batch of a window passes on share those
100 ms (shell B has no batches, so each of its requests has 100 ms of its own).
At most 1024 requests wait for core at once; beyond that the oldest ends with
IPC_TIMEOUT carrying its age. An answer of core is passed on under the window's
id, which may be longer than the shell's own: an answer within a few bytes of
the message limit may exceed it then, and the window gets IPC_MESSAGE_TOO_LARGE
instead. A request from core to a shell gets -32601 IPC_METHOD_NOT_FOUND. When a
window starts to show another document, loses its renderer or closes, or the
windows are remade after the engine was lost, its page ends: answers for it are
dropped and logged, never given to the next page, and what it left waiting for
the link is given up, except a `stop` or a `pause`, which still goes to core
because nobody would hear that it did not, and for the same reason also later
than `heartbeatTimeoutMs`. A `stop` or a `pause` before the page's last waiting
`play` is given up with that `play`. The shell logs the pipe hop's statistics
when a connection ends or is closed, and each page's statistics when the page
ends or its window closes.

## Contract behavior by subsystem

Guardian creates server endpoints before it creates children, suspended and
inside the top-level Job, and drains their stdio on dedicated
threads. Candidate pipe names use a random 128-bit runId and guardian, core,
audio and audio-clock suffixes. Guardian accepts core, audio, shell, report, probe
and test clients; core accepts shell and probe, and test when diagnostics are on
(the minimal core admits at most 16 sessions at once, a candidate in
docs/dev/core.md); audio accepts core and optionally
shell. The clock record has a pipe of its own without a hello, the one with the
audio-clock suffix (`ClockFeed`, below). Windows pipes use overlapped duplex
handles, byte mode, 64 KiB buffers (the clock pipe has none),
unlimited instances and PIPE_REJECT_REMOTE_CLIENTS. The first listener instance
uses FILE_FLAG_FIRST_PIPE_INSTANCE. The listener creates the replacement before
returning an accepted stream; a failed replacement retains the connected client
for the next accept. Accept has a deadline and a cloneable closer; each call
reaps its own connect operation before returning, so it can move between threads.
An already-disconnected client is accepted and its remaining bytes are readable.
Client opens use SECURITY_IDENTIFICATION and bounded WaitNamedPipe retries.
RunId is 128 random bits encoded as exactly 32 lowercase hexadecimal digits;
PipeName combines it with schema-owned prefix and suffix constants.

Each instance receives the same explicit protected descriptor. The owner is the
current user. The DACL first denies NETWORK, then allows the current user's SID.
When the process token is an AppContainer it also allows that process's own
container SID: Windows requires both identities to open the process's pipe or
section. Ordinary application processes have exactly the first two entries.
The descriptor never grants all application packages or Everyone.
The current user is always the user SID of the process token, read through its
pseudo-handle, also on a thread that impersonates another identity; in an
AppContainer that is still the user, so the owner stays the user there too. Pipe
instance and section handles are not inheritable.

The runId is not a secret. Identities that may not open a pipe can still list the
pipe names, read the runId from them and create a missing name of the run first;
the real listener then fails with Win32 number 5. A client therefore checks the
pipe it opened: it reads the owner from its handle (GENERIC_READ includes
READ_CONTROL) and accepts the pipe only when the owner is its own user SID. Any
other owner, or none, is refused with IPC_CONNECTION_FAILED, Win32 number 5 and the
detail "pipe owner is not the current user"; the detail, which may reach logs,
carries no SID, and the handle is closed. This refuses a pipe that another user
account created. A process of the same user creates pipes owned by the same SID,
so the client also reads the pipe's mandatory label and refuses a pipe labelled
below its own integrity level, or below medium for a client above medium, since
objects of creators at medium or higher carry no label; the detail is then "pipe
integrity is below this process". A sandbox at low integrity, an AppContainer
included, cannot stand in for a server of a client outside it. A process of the
same user at the same level, also one with a restricted token, passes both checks
(measured for a restricted token). Shell B (docs/dev/shell-electron.md) opens its
pipes through its Node-API module (crates/utai-pipe-node), which uses the same
open: SECURITY_IDENTIFICATION, the owner check and the label check, with the same
errors. Node then reads and writes the handle that the module gives it.

Each I/O operation owns an OVERLAPPED and a manual-reset event. Waits put its
completion event before the close event, cancel on deadline or local close, then
reap completion before releasing storage. A read that completed during cancellation
returns its data; a successful zero-byte read is retried. A write that times out
or fails may leave part of its frame in the pipe; the caller writes no more and
closes the stream. Broken-pipe writes leave reading available for final
peer messages. The os_error helper preserves Win32 numbers when errors are
normalized to BrokenPipe. No path flushes or disconnects the pipe; dropping both
halves closes the handle and preserves completed writes for the peer. Child
configuration comes from UTAI_RUN_ID, UTAI_ROLE,
UTAI_INSTANCE, UTAI_PIPE_GUARDIAN, UTAI_PIPE_CORE, UTAI_PIPE_AUDIO, UTAI_APP_ROOT,
UTAI_DATA_ROOT, UTAI_LOG_DIR, UTAI_PARENT_PID, UTAI_DIAG and UTAI_CRASH_SOCKET.
TEMP and TMP point to data/temp. The crash socket has a short name in data/temp,
and its path at most 107 UTF-8 bytes; a longer one is reported and logged, and
children are recorded as having no crash channel. Dumps use logs/crash.

Lifecycle is Spawned, InJob, Running, Ready, ShuttingDown, Ended. Readiness means
core connected with its listener open, audio opened or reported its device, and shell
pin checks passed with its primary window on the screen, which the shell says itself
with `shell.ready`. Core is ready before it has read its journal, because a disk that is
slow or held must not look like a core that does not start. Its candidate limit is
30 seconds.
Shutdown carries reason and deadlineMs; a clean child sends done and exits 0.
The six end classes of ADR-0028 are hang, Python error, native crash, clean
exit, silent exit and error exit; an exit code that is neither 0 nor a crash is
an error exit, also after a structured error.
Reserved customer exit values, the initial three restarts per 300 seconds and the
four starts in a row that never became ready are named constants. Backoff uses
named delay steps instead of forbidden numeric arrays. Exhaustion reports
`PROC_RESTART_BUDGET_SPENT` for the restarts and `PROC_NEVER_READY` for the starts.

Core owns long tasks with identity, progress, cancellation and a terminal state.
The `diagnostic` of a task (`WorkerDiagnostic`) says how the process ended that worked on
it, if the task failed or was lost for that: role, pid, exit decoding, end class and dump as
in `ProcEnded`, absent where they are absent there, and the last lines that the process
printed or, if it printed none, those of its log ([core.md](core.md#exports)). Updates
are limited to 10 Hz; UI changes at most once per second. Import remains a
candidate task kind. A task is failed when it ended without a result and the
reason is known, and lost when core cannot tell how it ended (ADR-0003 item 5b).
Cooperative cancellation followed by deadline termination needs supervision
measurements. Guardian
can start and kill workers using pid plus processStartTime, with explicit args,
environment and nested-Job choice. Diagnostic kill takes an optional exit code
and must verify identity and Job membership on the same held process handle. It
never kills by pid alone. Without a code the process ends with
`diagKillDefaultExitCode`, 1: the code that End task in Task Manager gave. This
was measured in the Processes tab for a process whose window ignored the request
to close (Windows 11 build 26300 and Windows 10 build 19045) and for one without
a window (Windows 11), and in the Details tab for one with a window (Windows 11).
A program that closed on the request of the Processes tab ended with its own code.

Core restart replays the recorded commands, describes audio and reconciles transport
and exports ([core.md](core.md#taking-audio-over)). `engine.describe` lists each export
that runs, and how the last ones ended, as an `ExportState`: the `export.run` that began
it, the frames that it has, and the `export.finished` that ended it. So a new core can go
on with an export, or tell its end, without having begun it. While no core is there, playback
goes on for `coreAwayMs` and is then held with `AUDIO_CORE_AWAY`; exports go on
([audio.md](audio.md#sessions-and-shutdown)). A request for transport or
an export that comes before core has audio waits at most `coreAwayMs` from the start of
core; the shells keep a request for a core that is away no longer either, but for a kept
`stop` or `pause`, whose wait begins anew when a core ends ("Relays", above). The answer to
`doc.apply` follows the flush of the journal; a command that cannot be recorded is not
made and gets `JOURNAL_WRITE_FAILED`. How the journal looks, and what happens to an
unfinished, damaged or unreadable one, are in
[core.md](core.md#the-command-journal). `doc.changed` with `refetch` says that another
document is there, or none, or that `setAside` in the snapshot is another one: a window
fetches everything again and compares no revisions, because the new one can be lower or
the same. Core sends it to each shell that connects, too, once it knows whether there is a
document, so a window shows after a restart of core what the new one has. While there is
no document, `doc.recover` has the choice of the user
([core.md](core.md#the-document-at-work)). No journal reader is part of this IPC crate.

The UI reaches core through a ShellBridge and the shell's pipe relay. A rebuilt
window refetches state. Snapshot/range queries page large document data; edits
have client sequence and durable revision acknowledgements. Settings live in
`config/settings.json`, which core alone writes: `settings.get` answers all
values or the one of a key, `settings.set` answers once the file is written, and
then `settings.changed` gives every window the key with its new value. `setAside`
in an answer says that the file was bad and where it was kept; core repeats it
until it ends (docs/dev/core.md, "Settings"). A setting cannot be
removed, because the wire takes no null for a required field; a key that needs
"as if it were not set" gets a value for it. Logs are read from disk by offset
(see the log messages below).
Exports are core tasks. `export.run` names the revision of the document to
render, and audio renders that one or fails. Transport and audition have
identical types whether core relays them or audio.direct is negotiated. The
initial integration routes them through core; the minimal core relays only
`transport.command` so far (see "What the minimal core and the guardian do not
do yet"). Popup creation requests the shell main process to create a top-level
window; renderer window.open is refused. Shell-specific adapters stay outside
the shared UI. Audition keep-alive belongs to the main process and stops when
its renderer dies.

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
cleanup, ACL checks, fatal refusal classification,
dump placement and shutdown ordering remain shell integration responsibilities.

`report.show`, `report.hide` and `report.pressed` go between the guardian and its report
process, which shows a window of Windows while there is no interface or while it hangs.
The guardian sends the whole content with every change and a `number` that rises with
every new state, and `report.pressed` brings the number back, so that a press for what
is no longer there does nothing. Only a Stop and an exit count always. What the window
says, and what the guardian does with each button, is in
[report-window.md](report-window.md).

`shell.rendererGone` (`RendererGone`) names the window, the kind and the
action; reason, pid and exit code are optional. Shell A names the window whose
webview reported the loss, for a helper process too, and sets neither of the
optional `serviceName` and `name`. Shell B leaves the window empty for a helper
process of the engine, which no window owns, and adds the helper's
`serviceName` and `name` when the engine gives them as text that is not empty.

`shell.windows` (`ShellWindows`) tells the guardian which windows are open: the main
window first, and of each its number, which is never used twice in a run, its kind, the
`params` with which it was opened, and its `place` if the shell knows it. `next` is the
number of the next window. The guardian keeps the last one since `shell.ready` in memory, and `shell.windowsBefore` gives a
shell what it is to open again: nothing at the first start of a run, every window at the
first start again, and the main window alone after that ([guardian.md](guardian.md)).

Audio opens files itself and never receives blocks of PCM from core. Loading a
project replaces all prior voices. Graph includes tracks and clips and reserved
empty bus, send and insert arrays. Source paths do not imply sample conversion.
Edits take effect at block boundaries and become audible within two blocks.
Transport commands use a serial sequence queue; an earlier play cannot follow
a later stop. The Stop of the report window has no place in that queue, because it comes
from the guardian (`transport.stopAll`). So `stops` counts it: `transport.stateChanged`
tells the windows the count, a play brings it back, and audio refuses one with a lower
count than its own. If no audio process takes the Stop, the guardian sends the same request
to core, which then tells the windows ([core.md](core.md#while-audio-is-away)). Preview is
latest-owner-wins. Audition uses an immediate bus, with keep-alive and release timing still candidates. Offline exports use the
same renderer, write a temporary sibling file, and rename only after success.
Formats, bit depth, range and metronome inclusion are explicit. Progress is in
rendered frames; injected timing delays must not change output bits. Audio death
ends exports as failed or lost (ADR-0033) and silences held audition. The next audio
process has a new epoch, and core brings its transport to the last position that audio told,
paused, or stopped if it was stopped. Core tells the windows, with
`engine.status` and `transport.stateChanged` ([core.md](core.md), "While audio is away").
Import decodes once to RF64/W64 intermediate storage using atomic writes.

Device selection reports default or explicit endpoint, mix format and Bluetooth
status. Device changes are reported within one second. Service restart and
session-logoff resume policy remain open. Counters and batched glitch events
publish at 10 Hz when changed. Device threads only write preallocated event rings,
never allocate or log, and count dropped events instead of blocking. Peaks and
products travel by content hash and file reference. The tile URI scheme refuses
audio content types and PCM-sized bodies; CSP and scheme origin are shell work.

Candidate heartbeats are 1 second, with 10-second deadlines for core, audio and
shell and 30 seconds for workers. Core sends from dispatch, audio from its
dispatcher and never from the device thread, shell from its event loop, workers
from a dedicated thread. A step that keeps the sender from beating is announced
with `busy` in the heartbeat before it, and at most `readinessTimeoutMs` of it
counts. The guardian counts only the time in which its own loop ran on schedule,
so sleep needs neither another clock nor a grace period; Modern Standby is still
to measure. [guardian.md](guardian.md) has the whole rule. The low-traffic
guardian connection carries the heartbeats. Third-party executables send none and
are not judged by them.

Diagnostics require both a compile-time feature and runtime opt-in; release
availability needs review. `diag.inject` goes over the link to the process that
shall have the fault, and its `Fault` has only what a process can do today: the
access violation and the fast-fail of the guardian
([guardian.md](guardian.md)). A new fault of the core, the audio engine or a
shell is one more value. A process answers a value that it does not have with
-32602. Test-child command-line modes separately cover loader
failure, native failures, busy loops, held locks, long calls, stdout flooding,
grandchildren and clock writing. This contract defines the names of those modes,
not what they do. Shell A alone serves `diag.clockMapping` and
`diag.clockChannel`, which compare the ways of the clock record to a page
([shell.md](shell.md)); shell B refuses them as it refuses every diagnostic
method.

Each process writes English rolling logs from startup. The keys and levels of a
line are listed in [logs.md](logs.md) alone; the contract has no type for a
line, only its limit `logLineMaxBytes` (256 KiB without the line end). Timestamps
carry local UTC offset and milliseconds. Candidate rotation is 16 MiB; chains and
retention are in [logs.md](logs.md). Captured stdio has files of its own, and
data values are written in UTF-8 without escapes (ADR-0013 items 17b and 17c).
ADR-0013 item 17 decides the route of each shell's log: the Electron shell
writes to stdout for the guardian, the Tauri shell its own file. Run sentinels
need measurements.

A window reads the log files through core (candidates, contract 0.8).
`log.sources` gives the folder, the first 8 digits of this run and one
`LogSource` per chain of files (instance, run and kind): this run first, then the
newest runs. `source` is the name of the chain's file with the highest index,
its newest one, because a later start of the instance in the run begins above
the highest index ([logs.md](logs.md#a-chain-of-files)); `bytes` and
`modified`, the last write, come from the folder listing, which lags behind for
a file that is open, so no offset may be computed from them. Chains that do not fit into the
answer are counted in `omitted`. `log.read` takes a file name, never a path, and
at most one of two offsets: with `fromOffset` core collects whole lines from
there on, with `beforeOffset`, or without an offset from the end of the file,
backwards. Either way at least one line comes if there is one, then lines while
their JSON form stays within `maxBytes`, of which at most `logReadMaxBytes`
(64 KiB) counts. A line that has no end within `logLineMaxBytes`, also at the
end of the file, or whose JSON form alone is over twice `logLineMaxBytes` and
two bytes (512 KiB + 2), comes as its first 1,024 bytes and ` [cut]`; a long
stretch without a line end also ends at each multiple of 512 KiB in the file.
So an answer always fits a message, and every read that does not stand at the
end moves on. `startOffset` is the next `beforeOffset` and `nextOffset` the next
`fromOffset`; `eof` says that no whole line follows, `unfinishedBytes` how many
bytes after `nextOffset` have no line end yet, at most `logLineMaxBytes` for an
offset that core gave. A file that is not there is `STORAGE_CANNOT_READ` with
OS error 2; one that another program holds is tried again for up to a second.
`previous` names the next lower file of the chain when the lines reach the start
of the file, and `next` the next higher one with `eof`; core looks for the later
file before it reads, so a file with a `next` has been read to its end. There is no
notification: a page that follows a file asks again. One log request of a
session is open at a time; all windows of a shell share its session, and a
request while another is open gets `IPC_TIMEOUT` with `timeout_ms` 0, after
which a page asks again.

Dump sidecars carry identity, exit decoding, trigger, log tail and size. How long
and how much is kept is provisional
([crash-capture.md](crash-capture.md#what-stays-in-the-crash-folder)); dump flags
remain open. Dumps may contain sensitive application data and stay within the
project's controlled storage.

`DumpMetadata` is the record of one crash. Only role, pid and logTail are always
there; any other field that is absent is not known, as the end of a process that
caught a panic and still runs. `dumpFile` is the name of the dump and not its
path. A crash without a dump has `noDumpReason`, and in `noDumpDetail` an English
text such as a failed call with its error number. An end without a crash code, a
request or a dump gets no record. `ProcEnded` has a `noDumpReason` if the process
ended with a crash that left no dump. Its `dumpPath` names the dump of the crash
handler, or else the last dump of a panic, which can be older than the end; so it
can be there beside a reason. The guardian writes the dumps and the records
([crash-capture.md](crash-capture.md)).

`endClass` of `ProcEnded` is optional, because an end without an exit code has no
class. Every end with a code has one of ADR-0028 item 1; a program that gives up
and one that the Task Manager ends are `errorExit` ([guardian.md](guardian.md)).

`exitCode` and `exitCodeName` of `ProcEnded` are absent when the guardian could
not read the exit code, and `stdioLogPath` when it does not know the file that
holds the output of the process. `pid` is absent when no start of the instance
succeeded, so that there is no process to name; then only `role`, `instance`, empty
`lastLogLines` and `error` are there. `error` says why an instance stays off until
UtaiEditor starts again or, for the shell and audio, the user asks for another start, in a
text for the user: `PROC_RESTART_BUDGET_SPENT`
(`component`, `restarts`, `minutes`) when its restarts within the window are
used up, `PROC_NEVER_READY` (`component`, `starts`) when none of its last starts
became ready, `PROC_NOT_ENDING` (`component`) when nobody saw it end, so that it may
still run, `PROC_START_FAILED` (`role`, `call`,
`os_error`) when its only start failed, and `PROC_STAYS_OFF` (`component`) when its
launch plan entry allows no restart or a shell has refused its start.
`PROC_NOT_ENDING` lasts only until the process has gone, and nobody gets another start before
that. Then `proc.restarting` says that the instance starts again, or the same
`proc.ended` comes once more with the error that holds from then on. `component` names
the part as the IPC codes do, for example `audio`. An end without `error` was a
clean exit, or the instance is started again, which `proc.restarting` says.

| `noDumpReason` | Meaning |
| --- | --- |
| `noChannel` | The process had no channel to the crash server, or the server was down. |
| `notRequested` | The channel was there, but no request for a dump came, for example because the process ended with a fast-fail, which runs no code in it. |
| `refused` | The server refused the request. |
| `interrupted` | The process asked for a dump, but none was finished before it ended. For the dump of a process that hangs (`hangWatchdog`): it was stopped by its limit, by the end of the process, or for a process that asked for its own dump; `noDumpDetail` tells which. |
| `writeFailed` | Writing the dump failed. |
| `notStarted` | The process never ran its own code: the loader ended it, for example with 0xC0000135 or 0xC0000142. |

Clock snapshots use the source's exact layout and CRC. Writer stores seqBegin,
then a release fence, payload and checksum, then seqEnd with release ordering.
A mapped-memory reader must read seqEnd separately first, capture the payload,
then read seqBegin separately last; validate magic, version, size, equal sequence
and CRC. Retry at most three times and retain the last good snapshot.
ClockPublisher and ClockReader implement native shared-memory publication over
32 AtomicU32 words. No 64-bit atomic store can combine a sequence number with
payload or checksum bytes. Publication prepares the full record and checksum
locally before storing seqBegin; between that store and seqEnd there are only
payload/checksum stores. It allocates nothing, takes no lock and calls no system
API. It belongs on the audio publisher thread, not the device callback
(ADR-0008 item 18). The publisher owns the wrapping sequence number and ignores
the caller's seq_begin. A new publisher resumes the view's last seqEnd.

Readers use Relaxed 32-bit loads and Acquire fences so that a read-only mapping
is valid. The single-attempt API reports the failed check; the bounded read API
retries clockReadAttempts times, keeps the last good record and counts failures
and retained reads. A fresh zero record reports NoRecord. The step APIs and
shared order constants drive both production code and the interleaving tests.
Cross-process stress checks sequence, checksum and every derived payload field.
On x86-64 neither test can detect a missing fence: the interleaving test assumes
one total order, and x86-64 keeps stores in order and loads in order, so the stress
test also passes with every fence removed and a Relaxed seqEnd store (measured).
The fences rest on the argument written at ClockWrite in shared_clock.rs. Only a
run of the stress test on ARM64 hardware, or a check of the steps with a tool that
models weak memory, could show a missing fence.
The generated snapshot codec remains the binary layout and checksum authority.
The TypeScript reader is `ui/src/bridge/clockReader.ts`. In shell A it reads a shared
buffer once per animation frame, into which the shell copies each record under a
number of its own. `webView2Clock.ts` takes the buffer from the shell, holds one at
most, and releases it when another comes and when the page goes away. In shell B it
takes the records as binary messages, through `utaiShell.clock`. Within an epoch it
never goes back to a record from before the last good one, whichever way it comes. So
a writer whose numbers do not go on from the last one needs another epoch: with the
same epoch its records are refused until their numbers reach that last one. The counts
of the reader are `ClockReaderStats`: `badSequence` and `badChecksum` are the attempts
whose copy failed that check, and `kept` the reads that brought no record to show, so
that the last good one stayed.

ClockSection creates a protected Local\utai-<runId>-clock-<publisherId> mapping,
where publisherId is 64 random bits encoded as 16 lowercase hexadecimal digits.
It uses the exact same descriptor builder as the pipes, including the conditional
AppContainer entry. A duplicate existing name fails with IPC_CONNECTION_FAILED
and Win32 183. A publisher retains its named section handle. Readers obtain the
name from clock.describe, validate its form, open and map it read-only (the view's
pages are PAGE_READONLY), then close the section handle. The tests read the
descriptor, the inheritance flag and the page protection back from the objects
that PipeListener and ClockSection create themselves. The view retains the old
record even after its publisher
exits; a new audio process publishes a new random section name for the same run.
A view alone does not keep a name registered once all section handles close.
Creation and open failures identify the publisher role and preserve the Win32
number; open also takes the local reader role for invalid-name diagnostics.

ClockFeed carries the record to the shell's main process on the pipe
`utai-<runId>-audio-clock`. Its thread reads the words of the publisher, plain
words of the process, and sends each new record as one binary clock frame. Nothing
else is on the pipe, in no build, and only the server sends. There is no hello: the
run is in the name, the client checks the owner and the integrity level of the pipe
as for every pipe, and each record carries magic, version, size and checksum. The
access list is that of the other pipes, so every process of the same user on this
machine may connect. The client it is meant for is the shell's main process, and
the feed serves one client at a time. A second one can connect too, but it hears
nothing until the first has left, and a third gets `IPC_TIMEOUT` if no place becomes
free before its deadline. So only the first record tells a client that it is served.

A client gets the newest good record as soon as it is accepted, also when nothing
is published any more, and then the newest one after each call of `changed`, if its
number is new. One that comes during a publication waits for the end of it. An older
record never follows a newer one. The pipe has no buffer, so a
write ends when the client has read the frame: a slow client finds the one record
that waited for it and then the newest, never a queue. A client that leaves, sends
anything or takes more than a second to read a frame is dropped. So a client keeps a
read waiting, and connects again when the pipe ends. The publisher calls `changed`
after each publication; it wakes the feed's thread and never waits for a client.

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

## What the minimal core and the guardian do not do yet

The sections above state the contract. The minimal core and the guardian
implement less of it so far (docs/dev/core.md, docs/dev/guardian.md):

- Link observability: guardian, core and audio write `link.stats` once after
  closing each admitted Ready connection. Core covers every audio reconnection.
  Audio reports on its main thread and leaves out a session whose close still
  has not completed at its last nonblocking shutdown check.
- Guardian diagnostics: `diag.jobMembers` returns live members, optional image
  basenames and private bytes, per-member errors and explicitly skipped
  identities. Both optional queries use the identity handle. Nested-job members
  remain in the outer job's answer; outside processes are absent.

- Readiness: the guardian counts a child Ready when the child's guardian
  handshake completes, a child of the role shell when it sends `shell.ready`,
  and any child once it runs if the launch plan says it does not connect, which
  the plans of the application say of none. Core
  reaches Ready after reading its environment,
  opening its log and creating its listener; it does not wait for the journal or
  for audio.
- Restart: the guardian starts core again only under
  `restart: onFailure`, which the plans of the application do not set for it. The next
  core has the document of the journal and takes over the state of audio. `clientSeq` is
  only logged.
- Snapshots: of the document, `doc.getSnapshot` carries the revision and the tracks'
  ids and names only, which is all the candidate `DocSnapshot` type holds, so a rebuilt
  window cannot refetch track kinds, clips, mix settings, the format, the tempo
  or the meter until that type grows; `doc.getRange` checks the tick order, the
  track id and that the track exists, and returns no items.
- Messages a window sends to core: core serves `log.sources` and `log.read` on
  a thread of its own ([core.md](core.md#reading-the-logs)). It answers
  `hw.subscribe`, `hw.unsubscribe`, `audition.start`, `device.list`,
  `device.select` and `engine.counters` with -32601 `IPC_METHOD_NOT_FOUND`
  (component core), and ignores every notification from a session,
  `audition.stop`, `preview.start` and `preview.stop` among them. Of the
  messages routed to audio it relays only `transport.command`, with its own
  sequence numbers, and cancels exports with `task.cancel`. The shell passes
  all of these to core (`shell/tauri/src/hop.rs`), while the routes of the
  schema name audio or the hardware sampler for most of them.
- Messages from audio: core passes on `transport.stateChanged`, turns
  `export.progress` and `export.finished` into task updates, and keeps the last
  `transport.position` to itself (docs/dev/core.md); it drops the other
  notifications of audio, `device.changed` and the glitch notifications among
  them. Once a format is set, it sends the whole `engine.loadProject` after
  each recorded group of edits and whenever audio connects, unless audio ended
  twice in a row while it loaded that project and the user has not asked for it since, and
  does not use
  `engine.applyEdits`. Of the answer to `engine.describe` it does not use the counters.
- Clock: the audio process publishes no clock record yet, so nobody but the test
  child serves the clock pipe (docs/dev/guardian.md, `clockWriter`).
- Audio loss: core says that audio is restarting and shows the transport at rest,
  fails what it had sent to audio with `IPC_PEER_GONE`, lets later requests wait
  for up to 5 s, reconnects, and sets the position of a new audio process, but not its loop
  (docs/dev/core.md, "While audio is away"). An export whose
  end audio did not tell ends as failed or lost once the guardian says that the process ended
  (docs/dev/core.md, "Exports"). Audio has `restart: onFailure` in the plans of the
  application, so the guardian starts it again until its restarts are used up
  (docs/dev/guardian.md, "Starting again").
  After a `proc.ended` of audio with an `error`, which says that it stays off, and after a
  clean exit, core lets go of a link to audio that it still has and looks for none, reports
  the engine down and answers a Play and `export.start` with the error of that status. That
  is so until the user starts the sound again with `engine.startAgain` and the guardian
  agrees to the `proc.startAgain` of core, or, after `PROC_NOT_ENDING`, until the old
  process has gone and `proc.restarting` says that the next one follows. The same request of
  a page gives audio a project that core keeps back.
- Heartbeats: core, audio and the shell send them to the guardian, which reports a
  silent process in its log and dumps it. It ends one only if its plan entry says
  `restart: onFailure`, as those of audio and the shell do, or it is stuck in its own
  crash (docs/dev/guardian.md, "A child that hangs").
  Core checks no heartbeat deadline of its sessions. The guardian
  sends core, audio and its report process `session.shutdown`, always with the reason
  `userQuit`, when the end of the program begins (docs/dev/guardian.md, "The end of the program"),
  audio its own because its process lives on without core ([audio.md](audio.md#sessions-and-shutdown)),
  and no `app.prepareQuit` before it. It logs `shell.pinCheck`,
  `shell.refused` and `shell.rendererGone`, and the report window shows the error of
  `shell.refused`. Nobody sends `shell.uiAudioEmitted`.
  Of the `proc.*` notifications the guardian sends core `proc.started`,
  `proc.ended` and `proc.restarting`, and the last of them about each other
  instance when core becomes ready, and a shell the `proc.ended` of a core that
  stays off, whose error the shell passes on in `shell.coreLink`
  (docs/dev/guardian.md, "What core hears").
- Elsewhere: the guardian starts a process again only under `restart:
  onFailure`, which the plans of the application set for audio and the shell, or when the user
  asks for it, a shell in the report window and audio through core, answers
  `worker.spawn` and `worker.kill` with -32601, has no ShuttingDown state and
  does not infer the Python-error end class. The audio process (`crates/utai-audio-engine`, docs/dev/audio.md)
  has a WASAPI output that opens at the first Play and a null output for
  tests; `tools/dev/app_root.py` writes a launch plan that starts it;
  core's tests still use the test-only `workers/stand-in-audio`.

## Vectors and validation

`crates/utai-ipc/tests/conformance.rs` is the Rust vector writer. Set
UTAI_WRITE_VECTORS=1 only for intentional regeneration, then run its conformance
test. Normal tests compare every byte and JSON expectation against the writer
and decode at multiple chunk widths. The checked-in vectors cover good/torn/CRC/
magic clock snapshots, normal/malformed/oversized/truncated framing and good/
wrong-type/short/long clock frames. `pattern.bin` holds three records of the pattern
that tests write on purpose (`crates/utai-ipc/src/clock_pattern.rs`), one after the
other; the test of the clock test page compares its own copy of the pattern with it.
Python independently decodes clock vectors using struct and zlib. A schema edit without regeneration must fail the drift
control. Strict TypeScript compilation, Rust formatting, Clippy, workspace tests
and the full baseline are required before accepting a contract change.

Every future contract revision increments protocol.minor. Candidate changes are
reviewed between implementation batches, regenerated and checked by the same
suite; compatibility choices require measured evidence and an ADR update.
