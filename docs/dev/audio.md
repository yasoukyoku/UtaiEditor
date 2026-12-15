# Audio rendering, output and export

`audio.exe` is the windowless audio process. It opens source files itself; sample
buffers never cross a pipe. A dispatcher owns sessions, transport commands,
project commits and export tasks. A loader prepares projects in arrival order.
A render thread fills a preallocated ring; a real-time thread copies its blocks
to the output. A separate control thread creates, starts, stops and releases
output resources. Export workers use the same deterministic render function.

## Environment and startup

| Variable | Check |
| --- | --- |
| `UTAI_RUN_ID` | Exactly 32 lowercase hexadecimal digits. |
| `UTAI_ROLE` | `audio`. |
| `UTAI_INSTANCE` | 1-32 ASCII letters, digits, underscores or hyphens. |
| `UTAI_PIPE_GUARDIAN`, `UTAI_PIPE_CORE`, `UTAI_PIPE_AUDIO` | Exact protocol prefix, run id and corresponding suffix. |
| `UTAI_LOG_DIR` | Absolute folder path, created if missing. |
| `UTAI_DIAG` | `1` enables diagnostics only in a build with feature `diag`. |

The candidate command line is `audio --output default|null [--tap PATH]`.
The output defaults to `default`. The tap requires an absolute path and both
diagnostic switches. Unknown, repeated, missing-value or unavailable arguments
fail configuration. Configuration failures emit one English stderr line naming
the variable or argument and exit 1. Unknown/repeated arguments are printed as
given: printable ASCII (0x20-0x7E) unchanged, every other character as a
`\u{..}` escape. `--tap` without diagnostics says `--tap is unavailable because
diagnostics are off`. Stdout is unused.

Startup opens `Logger::new(log_dir, instance, "audio", run)` and writes
`audio.started`, creates the exclusive audio pipe listener, then opens or
reports the output on the control thread. Only then does it connect to guardian.
Thus the output's status is logged before guardian sees Ready. The hello carries
the actual PID, creation FILETIME, QPC frequency, protocol constants and build id
`utai-audio-engine`. The dispatcher sends increasing heartbeat sequences at
`HEARTBEAT_INTERVAL_MS`, skipping `NoRoom`. Other guardian send failures log
`audio.forwardFailed {component: guardian, reason}` and end the process. Guardian connection retries a missing pipe for at most ten seconds.

The epoch is a nonzero system-random `u32`, fixed for the life of the process.
It is returned by successful loads and included in transport notices and the
engine description. No project sample rate is inferred from the output.

There is no device backend yet. `default` starts successfully, logs
`stream.unavailable`, and refuses Play with `AUDIO_OUTPUT_UNAVAILABLE`.
`null` opens at the candidate startup rate of 48000 Hz, stereo, with a period
of one engine block. A project with a different rate causes control to stop and
join the real-time thread, close and reopen the output at that rate, and resume
with a new generation and the same transport position and state.

## Sessions and shutdown

The audio pipe admits `core`, and `test` when diagnostics are enabled. The hello
PID must equal the pipe client's PID. A compare-and-swap reserves the sole place
inside the hello check. Every role, PID or occupancy refusal uses
`AUDIO_PEER_REFUSED {role, pid}` and a short drain. A diagnostic test peer uses
exactly the core request and cleanup paths. The dispatcher releases admission
when it handles Ended; a reconnecting client retries refusals for up to two
seconds in the tests.

The core session ending stops transport at its current position, changes the
generation, finishes any active tap, and cancels exports without notifications,
with the commit rule below.
The project remains loaded, and another core session may connect. Late export
completions for removed tasks are discarded.

Guardian's `session.shutdown {reason, deadlineMs}` stops transport, finishes an
active tap (waiting at most 500 ms; control's own shutdown finishes it
otherwise), marks export workers cancelled, removes their temporary files and
joins only until the shared deadline. A worker that had already passed its
commit arbitration point is never reported cancelled: its rename retries for
about one second, so cleanup waits for it up to 1.2 s past the deadline and
reports its outcome; if it still has not ended, it is reported `failed` with
`EXPORT_FAILED` and `export.commitUnfinished` is logged, although the rename
may still succeed. Terminal notices reach a connected core before its links
close. Acceptance stops, session links close under the same deadline, and each
session link and `session.done` always get at least a 200 ms drain, even if
earlier cleanup used the deadline. Output-control shutdown uses a bounded join.
Loader and render joins at process exit get only 100 ms each; an unfinished
decode does not hold exit.
Cleanup runs once. A close-thread start failure closes on the calling thread.
Guardian disappearing uses the same cleanup and cancelled export notices, with
no `session.done`, and exits 1; an explicit shutdown exits 0.

| Request | Behaviour |
| --- | --- |
| `engine.loadProject` | Prepare off the dispatcher, then atomically commit a successful project before replying with its epoch. |
| `transport.command` | Apply commands serially; answer then notify for accepted operations. |
| `export.run` | Validate and accept immediately; render on a worker after earlier loads. |
| `task.cancel` | Accept only before an export's commit arbitration point. |
| `engine.describe` | Current epoch, revision, transport position, running exports and counters. |
| `engine.counters` | Engine underruns; other contract counters are zero or empty. |

Every other request on any link receives method-not-found (-32601), component
`audio`. This includes apply-edits, devices, audition, stop-all, clocks, peaks
and imports. Other notifications are ignored. All dispatcher sends use
`SendWait::NoWait`. Dispatcher input is a bounded channel of 256 messages;
producers wait for room. As in core, only `NoRoom` drops are counted, per link,
and logged as `audio.sendDropped {role, pid, dropped}` at most once per 60
seconds. A send that fails because its link has ended is the normal end of a
session and is not logged; a message refused by a link that can still send logs
`audio.forwardFailed {role, pid, error}`.

## Loading and decoding

Before preparation, a project rate outside 8000-384000 Hz gets -32602 without
changing anything. Tracks and clips are checked in graph order. For each clip,
open/read errors precede damage or unsupported-format errors, then a differing
sample rate is refused, then source bounds are checked. English load error
details identify the clip and path. Source start and length must be nonnegative;
their sum and timeline start plus length must fit `i64`; the source end cannot
exceed the decoded frame count. Zero-length clips contribute nothing.

The cache key is canonical path, file size and last-write time. If
canonicalization fails after a successful open, the absolute given path is used
instead. Each clip's entire preparation runs inside the tested decode panic
wrapper, so panic errors identify that clip and its path. The whole preparation
runs inside a second wrapper: a panic in the track and project assembly outside
a clip body becomes `DECODE_CORRUPT` with an empty `path` and a detail that
names no clip, and the process stays alive. A successful load retains only files
it uses; a refused load leaves the current cache and project intact. Shared decoded buffers keep an export snapshot alive even when
later loads replace the playback project. Repeated clips and repeated loads
reuse buffers. `audio.loaded` records the number of files actually decoded.

The loader is an ordered queue and may remain unbounded. Dispatcher input is
bounded independently. Several load requests may wait without blocking
the dispatcher; answers and successful project commits preserve arrival order.
The last successful load wins. A normal load preserves state, position and
generation. Render takes the project at a block boundary; queued blocks remain.
A rate-changing null-output reopen changes the generation. Small test sources
load within core's ten-second request limit; large files may take longer.

`utai-audio-decode::decode_file` returns the file rate, one or two channels,
frame count and interleaved `f32` samples. Its format registry currently has WAV
only. Before Symphonia, preflight reads RIFF/WAVE and `fmt `, checks supported
PCM/IEEE-float/extensible tags and verifies complete data and frame alignment.
Unsupported tags, channel counts and sample widths are distinct from damage.
Recognized RF64/WAVE, BW64/WAVE and Sony Wave64 riff-GUID headers are unsupported.
Other short or non-RIFF/WAVE headers, no complete format before data, missing
data, truncated chunks or later decoding failures are damaged. A data chunk
needs all declared data bytes, but may omit its final odd-byte pad. Chunks before
data still require padding. Preflight determines the exact sample count; decoding
reserves that capacity once with `reserve_exact` and refuses excess samples. An I/O failure other
than unexpected EOF is cannot-read, preserving its OS number. Symphonia error
messages and its `Unsupported` variant never decide this classification. A WAV
reset request is damaged rather than silently restarting a checked data stream.

Sources may be unsigned 8-bit PCM, signed 16/24/32-bit PCM, or 32/64-bit float.
Integer normalization divides by `2^(bits-1)`; unsigned 8-bit uses
`(value - 128) / 128`. A float64 source is cast to float32. A float32 buffer has
only 24 significant binary digits, so 32-bit integer sources lose precision;
16- and 24-bit integers round trip exactly. No thread changes the floating-point
environment, including flush-to-zero or denormals-are-zero modes.

## Mixing and the render function

Engine buffers are candidate stereo, interleaved `f32`. Mono is copied to both
channels before processing. `project::render(project, start, destination)`
renders consecutive timeline frames with no dependence on block partition or
thread timing. It fills silence outside clips, beyond content and near `i64`
overflow. Checked or saturating arithmetic also protects seeks and loops.

For clip-local frame `k`, the candidate fades are:

```text
fadeIn  = min(1, k / fadeInFrames)
fadeOut = min(1, (lengthFrames - 1 - k) / fadeOutFrames)
```

A zero fade has gain 1. Each fraction and their product is computed in `f64`
from the frame number, then converted to `f32`. A source sample is multiplied
by clip gain, then the combined fade gain. Clips add in graph order into each
track's bus starting at `+0.0`. The bus is multiplied by track gain, then its
channel's pan gain; tracks add in graph order into a master bus starting at
`+0.0`. Each sample product and sum is a separate `f32` operation. This defines
a lone source `-0.0` as output `+0.0`. Bit identity compares `to_bits`, not float
equality.

Gain is `10^(min(gainDb, 24)/20)`; zero dB is exactly 1. Pan is balance, clamped
to [-1, 1]: nonpositive pan multiplies right by `1 + pan`, nonnegative pan
multiplies left by `1 - pan`; the other gain is 1. Gains and pan gains are
computed once in `f64` and converted to `f32`. Muted tracks contribute nothing.
Fades may overlap. A clip edge without a fade is a hard cut; the parameter
ramps of ADR-0008 item 17 come later. Tempo, meter and bpm are not used here:
core already converts ticks to frames. The metronome and reserved graph buses,
sends and inserts are ignored; the metronome is never exported.

## Transport, generations and positions

The candidate block size is 512 frames. Enabled loops end a rendered block at
the loop end and start another at its start, even when a loop is shorter than a
block. Only playback reaching the loop end from below wraps; Play or Seek at
or past that end continues linearly. Loop wraps do not change generation. A block records generation, timeline
start, frame count and the next timeline position for a completed loop span.
Playback renders silence indefinitely beyond content.

While playing, position is the timeline frame following the latest frame handed
to the output. Before any audio of a generation is handed over, it is that
generation's start frame. While paused or stopped it is stored. A sequence
counter protects generation/position publication; all these atomic operations
are sequentially consistent. A reader cannot accept a mixed pair.

Commands echo `seq` in `{seq, accepted, state}`. Every accepted answer precedes
`transport.stateChanged` with the same sequence, epoch and position after the
operation. A refused operation sends no notice.

- Play starts at the current position, with silence if no project is loaded.
  It requires an open output with a running real-time thread. The Play that
  starts the tap restarts that thread; if it cannot start, the Play is refused
  with `AUDIO_OUTPUT_UNAVAILABLE`, nothing changes and no notice is sent. It
  records the latest play start.
- Pause preserves the current position.
- Stop returns to the latest accepted Play's start, initially zero. A Seek does
  not change that return point. This backward move is an explicit seek under
  ADR-0008 item 19.
- Seek requires a nonnegative frame; while playing it continues from there.
- SetLoop requires a loop. An enabled loop needs a nonnegative start before its
  end; a disabled loop is stored unchanged. It preserves current position.

Missing/negative Seek and missing/invalid enabled SetLoop return
`accepted: false`. Pause, Stop, Seek, playing SetLoop and output reopen change
generation; Play also starts a fresh generation. The dispatcher publishes the
playing bit and generation in one atomic value while holding the render
snapshot lock, before rendering can observe the change and before replying.
The render thread restarts from the generation start, never from a discarded
render-ahead position. The real-time loop rechecks before every write of at most
one block, discards older queued or partial blocks, and writes silence if no
current block is ready. A popped newer block triggers another transport load
and adopts that generation and playing bit; it is kept unless a still newer
transport publication has already made it old. Old audio therefore ends within one engine block.
`held` is unused.

## Output and real-time rules

`utai-audio-device::OutputControl` opens a requested format and returns the actual
rate, channels, period and a `Send` real-time half. Start, stop and close belong
to the control thread. `rt::RealtimeOutput` provides enter/leave, wait, and
interleaved-float writes. Wait returns any requested frame count, stopped, or a
numeric failure. The null backend uses QPC rational absolute deadlines and a
high-resolution waitable timer, waiting alongside a stop event. Late waits
return one period at a time until caught up; Stop signals the event promptly.

All real-time implementation code lives under `src/rt/`. It never allocates,
frees, locks, logs or touches files or pipes. Ring construction occurs once in
`render::ring`, with eight candidate preallocated blocks. The output loop keeps
a partial-block cursor, handles arbitrary periods, and fills any remainder with
silence. Before rendering begins the output gets silence. There is one marked
insertion point for a later preallocated live mix. Every chunk, including
stopped/empty-ring silence, is copied to one fixed 512-frame stereo scratch
buffer before that hook and written from it.

The loop counts completed blocks, stale drops, underruns and periods in atomics.
Empty-ring silence counts as an underrun only after current-generation audio
has been written; startup and seek prefill silence does not. The dispatcher
logs changed `rt.counters` at most once per ten seconds. Only underruns fit the
current `Counters` fields; the other new diagnostics remain in logs and public
library atomics. A failure stores its numeric code and returns the output half,
ring consumer and optional tap producer. Control polls for completion, joins,
and releases them on its own thread. The process stays alive. A real-time
thread start failure recovers the output half and ring consumer on control
without waiting (a failed spawn has dropped its closure when it returns), stores
the numeric OS failure and logs `stream.failed`; Play is refused until a later
start succeeds. Every start clears the stored failure first, so it always
matches whether a real-time thread runs. If the half cannot be recovered,
`stream.failed` reports `resourcesLost` and the output stays unavailable for the
rest of the process. Tap-writer start failure marks the tap broken and
logs `tap.failed`. Neither thread-start error panics the process.

The later WASAPI backend implements these traits: objects stay on control for
creation and release, while its Send wrapper joins MTA and MMCSS in real-time
enter/leave. The engine-to-device resampler belongs between the engine ring and
device writes, with preallocated state; neither export nor source decoding uses
it. WASAPI and rubato are pinned but unused in this implementation.

`tools/ci/check_realtime.py` scans only root `crates/utai-audio-*/src/rt/**/*.rs`.
It lexes nested comments, ordinary/raw/byte strings, chars, lifetimes and `!=`;
treats every `use` except a precise capture as an import, whatever attributes
precede it; checks bounded use trees and qualified/turbofish calls; and rejects
listed logs, panics, locks, allocation and I/O (a listed method name after `.`
only when called, so a field read passes). Renamed/glob imports, extern crates,
aliases of listed owning/locking types, `path` attribute keys (also inside
`cfg_attr`) and `include!` are refused. A workspace path, also one with a
leading `::`, must have `rt` as its first segment after `crate` or after a
`utai_audio_*` crate name; `self` and `super` are resolved against the checked
file's module and must stay inside `rt`. The script's exact plain-data
allow-list names the defining crate and a reason for each exception. Both
output and engine crates must retain `src/rt/mod.rs` when those crates exist.
Finding no matching file also fails. Removing a crate entirely remains outside
what this file-based check can prove: the lint is a list-based tripwire, not a
proof of real-time safety. The sixty-second allocation/free test is the
backstop for allocations and frees. Tests belong outside the real-time modules.

The allocation integration binary counts allocation and free operations on the
null real-time thread for sixty seconds, with a positive control on the same
flagged thread. Its Trace-level logger observes nothing in this build: the
`utai-audio-device` log edge enables `max_level_off`, compiling every log macro
out. The lint and static level keep logging off the real-time thread; that
logger guards against the static level being dropped later.

## Tap and exports

The diagnostic tap starts with the first Play and ends with the following Stop
or Pause, or process end. Shutdown and guardian-loss cleanup finish an active
tap before cancelling exports, waiting at most 500 ms; control's own shutdown
finishes it otherwise. If the tap's Play cannot restart the real-time thread,
that Play is refused and the recording ends at once. It records exactly the
current-generation samples handed to output, excluding inserted silence, in
float32 stereo at the project rate. Its sample-counted ring holds ten seconds even for short loop spans.
A writer thread drains it into a streaming WAV. Stop/Pause join and finish that
writer, including flush and sync, before their response. Later plays do not tap.
Overflow sets a flag; the writer logs `tap.overflow` once, drains what it has and
finishes. Tap open/write failures log `tap.failed`. A rate change finishes an
active tap at its original rate; that diagnostic recording does not resume.
The tap must move before the device resampler when that is added (ADR-0008
item 20).

Exports accept WAV integer 16, 24 and 32 bits or float32. An existing task id or
four running exports returns `accepted: false`. No successful or pending load
uses `AUDIO_NO_PROJECT`; unsupported combinations, empty ranges and oversized
RIFF requests are application errors. Validation precedes opening any file.

An accepted export inserts a barrier into the loader queue. It snapshots the
project resulting from all earlier loads; later loads cannot change it. If all
those loads fail without a previous project, the task finishes failed with
`AUDIO_NO_PROJECT`. Each barrier carries a process-unique job serial; stale or
repeated snapshots cannot start a later job reusing the task id. Cancelling a
job still waiting for its snapshot removes it immediately and sends cancelled
right after the answer; its eventual snapshot is ignored. Each worker renders the requested half-open frame range,
without looping, at the project rate in blocks starting at the range's start.
It uses `Encoder::write_frames` and runs independently of playback and devices.

Integer writing multiplies by `2^(bits-1)`, rounds half away from zero and clamps
to the signed range, with candidate no dither. Float output is unchanged and
unclamped. Integer16 uses PCM tag 1; integer24/32 use extensible PCM with matching
valid bits and mono/stereo masks 0x4/0x3. Float32 uses tag 3 and a `fact` frame
count. `WavWriter::finish` patches RIFF/data/fact sizes, flushes and calls
`sync_all`. Odd data sizes have a RIFF padding byte. Dropping unfinished writers
leaves incomplete headers and never panics. `file_size` checks the full header,
payload and padding against the maximum RIFF chunk size 4294967295.

Workers write `tempPath`, finish and close it, then rename over `outputPath`.
They never create output folders. A status compare-and-swap arbitrates commit
against cancellation immediately before rename. A running task accepts Cancel
only before that point; its answer precedes the cancelled notice. Failures and
cancellation remove the temporary file. Thread completion atomically changes the
status to ended and uses its previous value to decide whether cancellation won,
even if work failed concurrently. A thread-start failure uses `EXPORT_FAILED`
with fixed English text and the numeric OS error, and removes its temporary
file. Write/finish/rename errors always name the chosen `outputPath` in
`STORAGE_CANNOT_WRITE`, retaining the OS error.
Commit rename and cleanup removal retry Windows errors 5, 32 and 33 with short
sleeps for at most about one second; shutdown removals also respect its shared
deadline. Persistent removal failures log `export.cleanupFailed {path, os_error}`.
Retries never run on the real-time thread. Progress is monotonic, at most once per
100 ms apart from its mandatory final update. Completed tasks send total frames
before `export.finished {completed}`. An output commit never passes through a
device or resampler.

## Errors, logs and exits

| Code | Situation and parameters |
| --- | --- |
| `STORAGE_CANNOT_READ` | Source open/read or metadata failure; `path`, `os_error`. |
| `DECODE_CORRUPT` | Damaged input or a caught decode/load panic; `path` (empty for a panic outside a clip). |
| `DECODE_UNSUPPORTED_FORMAT` | Unsupported tag, channels or width; `path`. |
| `DECODE_RATE_MISMATCH` | Source rate differs; `path`, `file_rate_hz`, `project_rate_hz`. |
| `AUDIO_CLIP_BEYOND_SOURCE` | Negative/overflowing source bounds or end beyond source; `path`, `source_frames`. |
| `AUDIO_PEER_REFUSED` | Role, PID or occupied admission place; `role`, `pid`. |
| `AUDIO_OUTPUT_UNAVAILABLE` | Play without a usable stream; no parameters. |
| `AUDIO_NO_PROJECT` | Export without successful/pending load, or its failed snapshot; no parameters. |
| `EXPORT_FORMAT_UNSUPPORTED` | Unsupported container or integer/float width; `format`, `bit_depth`, `sample_format`. |
| `EXPORT_RANGE_EMPTY` | Negative start or start at/past end; no parameters. |
| `EXPORT_TOO_LARGE` | RIFF chunk size overflow; `limit_bytes`. |
| `STORAGE_CANNOT_WRITE` | Temporary-file write/finish or target rename failure; `path`, `os_error`. |
| `EXPORT_FAILED` | A caught export rendering panic, a worker thread-start failure, or a commit still running 1.2 s after the cleanup deadline; no parameters. |

Protocol framing, negotiation and validation use the existing IPC codes.
Application errors use `RpcError::application`; an invalid project rate uses
-32602, and unimplemented requests use -32601. Protocol choices also refuse an
export bit depth of 8 before dispatch, and permit only the declared containers.
No contract fields or methods were added.

Log files are `<instance>.<run8>.<n>.jsonl`. The first line is `audio.started`;
normal termination ends with `audio.exiting {exitCode}`. Events include
`stream.open`, `stream.unavailable`, `stream.failed`, `audio.loaded` (debug,
revision, clip count and decodedFiles), `audio.loadRefused` with its code,
`audio.sessionAccepted`, `audio.sessionRefused`, `audio.sessionEnded`,
`export.started`, `export.ended`, `audio.shutdown`, `audio.guardianEnded`,
`rt.counters`, `tap.overflow`, `tap.failed`, `listener.acceptFailed`,
`audio.forwardFailed` (guardian heartbeat failure, a session pump that cannot
start, or a message refused by a link that can still send), `audio.sendDropped`
(counted `NoRoom` drops with role and pid), `export.cleanupFailed` (path and OS
error), `export.commitUnfinished` (task id), and `audio.failed` for startup/link
failures. Program text and keys are ASCII English; values remain unchanged.
The real-time thread never logs.

The panic hook logs `audio.panic {message, location}` without exiting.
`unwind::caught` is the common helper around loading, decoding, export rendering
and thread entry. Recoverable panics become the errors above. An outer thread
panic exits 101. Configuration/startup/guardian loss exits 1; shutdown exits 0.
There is no panic-abort profile and no crash capture yet. Panics outside the
recoverable regions are not exercised by these tests.

## Candidate values awaiting evidence

| Candidate implemented | What will settle it |
| --- | --- |
| Real-time module set `crates/utai-audio-*/src/rt/**/*.rs` | Device/resampler integration, review of cross-module calls and allocation measurements. |
| Interleaved stereo `f32`; no dither | Golden render corpus and future channel/encoder requirements. |
| PCM16, extensible PCM24/32, float32 with fact headers | Interoperability with supported WAV consumers. |
| Header-based damage/unsupported classification | Malformed WAV corpus and decoder upgrades. |
| `--output default\|null`, diagnostic absolute `--tap` | Launch-plan and diagnostic-tool integration. |
| Null initially 48000 Hz stereo, one-block periods | Device integration and headless timing measurements; this is not a project default. |
| One system-random nonzero epoch per process | Restart and clock consumers. |
| Core admission, diagnostic test admission, sole place | Core reconnection and supervision policy. |
| Keep the project and current stopped position after core loss | Reconciliation with a restarted core. |
| Whole-file cache by canonical path, size, last-write time, current-project retention | Disk streaming, memory accounting and source replacement tests. |
| Refuse differing source rates | Import/cache rate-conversion design. |
| Frame-derived fades, ordered buses, gain cap and balance pan | Listening tests and golden mixes. |
| Position follows frames handed to output | Clock and latency integration. |
| Stop returns to latest Play start | Transport UX and explicit-seek semantics. |
| 512-frame blocks, eight ring blocks | Measured latency, underruns and later Hold policy. |
| Counter log interval ten seconds | Reporter and glitch-notification integration. |
| Float32 stereo tap at project rate, ten-second capacity, one recording | Diagnostic capture and overflow measurements. |
| Four concurrent exports | Resource accounting and cancellation measurements. |
| Export barrier after all earlier loads | Core task ordering and reconciliation tests. |
| Progress at most every 100 ms, plus final | Task/UI update costs and throughput. |
| Unrecoverable outer panic exit 101 | Crash drill and guardian end classification. |

## Known gaps

- No device output, WASAPI, device recovery, MMCSS, suspend handling or device
  selection yet; the null output is a timing sink.
- No engine-to-device resampler or device channel mapping, and no source rate
  conversion. Export remains at the project rate.
- No Hold, two-second read-ahead, parameter ramps, apply-edits, live voices,
  metronome, audition, preview, clock records or level meters.
- Sources decode whole into memory without a deadline or cancellation path
  (ADR-0008 item 32). Large loads can exceed core's ten-second request timeout
  and whole-file allocation exhaustion is not recoverable. Exit does not wait
  indefinitely for the loader; it leaves after its short join deadline.
- Pause, Stop, playing SetLoop, core loss and reopen read position before the
  real-time loop observes the new generation. The stored position can lag frames
  handed to output by at most one chunk (512 frames); resumed Play may repeat
  those frames. Device-clock integration in the later output work settles this.
- Rendering examines every clip for every frame; selecting relevant clips once
  per block is later work.
- A load can be heard after the ring's length plus one block, rather than the
  two blocks of ADR-0008 item 17. Unfaded clip edges remain hard cuts.
- Counters are logged at most every ten seconds, rather than published at 10 Hz
  as ADR-0008 item 8 asks; no glitch notification is sent. Blocks, stale drops
  and the real-time heartbeat have no dedicated fields in protocol `Counters`.
- Exports are WAV only and refused above the RIFF limit. RF64 and W64 of
  ADR-0008 items 10 and 34 remain future work.
- Integer32 sources lose precision in float32; float64 sources are cast down.
- The tap must move before the device resampler in the later backend work. A
  rate change ends an active recording; multi-rate diagnostic capture is open.
- Cleanup ownership for temporary files left by a dead audio process is undecided.
- Heartbeats are sent, but nobody checks their deadlines yet.
- Exit can come after the shutdown's `deadlineMs`: up to 1.2 s later for an
  export that is committing, plus the 200 ms minimum drains of the session
  links and of `session.done`, and the 100 ms loader and render joins at process
  exit. The guardian's shutdown handling, not implemented yet, has to allow for
  this.
