# Audio rendering, output and export

`audio.exe` is the windowless audio process. It opens source files itself; sample
buffers never cross a pipe. A dispatcher owns sessions, transport commands,
project commits and export tasks. A loader prepares projects in arrival order.
A render thread fills a preallocated ring; a real-time thread copies its blocks
to the output. A separate control thread creates, starts, stops and releases
output resources. Export workers use the same deterministic render function.

Each admitted connection that reached Ready writes one info `link.stats` after
it has ended and `Connection::close` has returned. Its fixed English message
accompanies `peer` (the role in the peer hello), `peerPid`, `stats`,
`unsentFrames`, `inboundWaits`, `discardedEvents`, `panickedThreads`,
`uncountedFrames` and `uncountedBytes`. `stats` is the unchanged
`SessionStatsResult`; outbound rows include frames queued but never fully sent,
which `unsentFrames` counts. The uncounted fields cover received frames without
an incoming stats row, including clock records, invalid notifications or
answers, answers without an open request, framing errors and unfinished frames
when the reader ends. Bytes count bodies; an unfinished frame uses the body
bytes received so far, or zero for a partial header. An empty header adds
nothing. Oversized frames use the announced length once, even if cut off;
broken headers use zero.
Only the main thread writes these reports, including during shutdown. If a
session close has not returned within the existing shutdown wait, the main
thread checks once more without waiting just before `audio.exiting`; if the
close is still incomplete, that link has no report. No shutdown wait is extended.

Counts are final only after the connection ended and was closed. Refused peers
and handshakes that never reached Ready have no line. A strong registry keeps
links until their reports are written, including links not yet dispatched.

`link.stats` is the only sign that a link's counts were written.
`core.audioDown`, `core.sessionEnded`, `audio.sessionEnded` and `proc.ended`
can precede it. When ending processes in order, wait in the
surviving process's log for the `link.stats` with the ended peer's `peerPid`
before ending that process. Read the guardian log to its end only after the
guardian process has exited. A process terminated from outside writes nothing;
the surviving end reports that link.

## Environment and startup

The debug-only `leak-samples` feature is a deliberately bad build for
`ipc-bytes-smoke`'s byte-verdict control (see `harness.md`). It is independent
of `diag`. Each `transport.stateChanged` adds 512 stereo source frames as JSON
numbers under `hold.error.params.samples`, using the final frame in that
message, including after an accepted seek. When the state has no hold, the
build adds one with `AUDIO_OUTPUT_UNAVAILABLE` to carry the samples, so clients
see a hold in every state of that build. Core forwards that notice unchanged.
Playback, tap and export remain unchanged. `audio.started` records
`leakSamples: true` only with the feature. The payload code is absent without
it. A compile-time error prevents any release build carrying `leak-samples`.

| Variable | Check |
| --- | --- |
| `UTAI_RUN_ID` | Exactly 32 lowercase hexadecimal digits. |
| `UTAI_ROLE` | `audio`. |
| `UTAI_INSTANCE` | 1-32 ASCII letters, digits, underscores or hyphens. |
| `UTAI_PIPE_GUARDIAN`, `UTAI_PIPE_CORE`, `UTAI_PIPE_AUDIO` | Exact protocol prefix, run id and corresponding suffix. |
| `UTAI_LOG_DIR` | Absolute folder path, created if missing. |
| `UTAI_DIAG` | `1` enables diagnostics only in a build with feature `diag`. |
| `UTAI_CRASH_SOCKET` | Optional: the guardian's dump server ([crash-capture.md](crash-capture.md)). Audio runs without it. |

The command line is `audio [--output OUTPUT] [--tap PATH]`. The output defaults
to `default`. Output forms are `default`, `null`, `id:<endpoint id>` and,
with both diagnostic switches, `null:<rate>:<channels>[:<mask>[:fail<n>]]`.
An id has 1-512 printable ASCII characters (0x20-0x7E); pass an id containing
spaces as one argument. A diagnostic rate is 8000-384000 Hz, with 1-8 channels. Rate, channel
count and fail count require non-empty ASCII decimal digits without a sign.
The optional mask is `0x` followed by hexadecimal digits, with either no set
bits or exactly the channel count. Without it the default mask table below
applies. The optional `fail<n>` requires the mask and a count from 1 to 100000;
it fails once, on that numbered wake while transport is playing, with
`0x88890004`. Idle wakes do not count, and tap relaunches do not reset the count.
For example, `--output null:48000:2:0x3:fail200` exercises the loss path without
a device. A diagnostic null stream opens at startup and never follows project
rate changes. A plain `null` stream follows the project rate.

Every `null:` value without diagnostics says `--output null:<rate>:<channels>
is unavailable because diagnostics are off`. Other invalid or missing output
values say `--output requires default, null or id:<endpoint id>`. The tap
requires an absolute path and both diagnostic switches. Unknown, repeated,
missing-value or unavailable arguments
fail configuration. Configuration failures emit one English stderr line naming
the variable or argument and exit 1. Unknown/repeated arguments are printed as
given: printable ASCII (0x20-0x7E) unchanged, every other character as a
`\u{..}` escape. `--tap` without diagnostics says `--tap is unavailable because
diagnostics are off`. Stdout is unused.

The first statement of `main` starts crash capture, and the second one sets the
level at which Windows ends audio at a sign-out ([guardian.md](guardian.md)).
Startup then opens
`Logger::new(log_dir, instance, "audio", run)`, writes `audio.started`,
`crash.capture` and `shutdown.level`, creates the exclusive audio pipe listener, then
starts output control. A null output opens or reports its failure there; a
device output opens nothing and logs `stream.deferred`. Only then does audio
connect to guardian, so that startup status is logged before guardian sees Ready.
The hello carries
the actual PID, creation FILETIME, QPC frequency, protocol constants and build id
`utai-audio-engine`. The dispatcher sends increasing heartbeat sequences at
`HEARTBEAT_INTERVAL_MS`, skipping `NoRoom`. Other guardian send failures log
`audio.forwardFailed {component: guardian, reason}` and end the process. Guardian connection retries a missing pipe for at most ten seconds.

The epoch is a nonzero system-random `u32`, fixed for the life of the process.
It is returned by successful loads and included in transport notices and the
engine description. No project sample rate is inferred from the output.

`default` resolves the Console-role render endpoint when the first Play opens
it. `id:<endpoint id>` opens that endpoint only. WASAPI uses shared, event-driven
output at the mix format, category Media, with a logged stereo float fallback
when needed. The stream stays running and writes silence while transport is
idle. A loss closes the output and, while playing, holds at the last position
handed to the device with `AUDIO_OUTPUT_LOST`. Nothing reopens automatically;
the next Play tries once to open again. A failed open refuses Play with
`AUDIO_OUTPUT_OPEN_FAILED` and leaves transport unchanged.

`null` opens at the candidate startup rate of 48000 Hz, stereo, with a period
of one engine block. A different project rate stops and joins its real-time
thread, closes and reopens it at that rate, and starts a new generation at the
same position and state. The diagnostic null form keeps its fixed format.

## Sessions and shutdown

The audio pipe exists from the start, but audio lets nobody in before the guardian has said
with its first request, `transport.stopAll`, how many Stops there were in this run ("Transport,
generations and positions" below). Without that request a play that is older than a Stop could
come first. A client that connects earlier waits for its hello.

The audio pipe admits `core`, and `test` when diagnostics are enabled. The hello
PID must equal the pipe client's PID. A compare-and-swap reserves the sole place
inside the hello check. Every role, PID or occupancy refusal uses
`AUDIO_PEER_REFUSED {role, pid}` and a short drain. A diagnostic test peer uses
exactly the core request and cleanup paths. The dispatcher releases admission
when it handles Ended; a reconnecting client retries refusals for up to two
seconds in the tests.

The end of a session ends nothing else. Playback, exports and an active tap go on, and
the project stays loaded. Requests that audio had received are still carried out, but
their answers are dropped. The next core learns from `engine.describe` what plays and
runs and how the last exports ended ("Tap and exports" below), takes it over and sends its
project ([core.md](core.md#taking-audio-over)). A load of the same project is not heard.

Playback does not go on without a core for ever. If a session that was ready has ended and no
other one has become ready for `CORE_AWAY_MS` (5 s), playback is held at its position with
`AUDIO_CORE_AWAY {seconds}` (`src/away.rs`):

- A connection that is refused, or that never becomes ready, is no core: it does not end this
  time, and its own end does not begin it. Each end of a session that was ready begins it anew.
- Only playback is held. A paused, stopped or held transport stays as it is, and exports go on.
- It never goes on by itself, as after the loss of an output (ADR-0008 item 13), also not when a
  core comes. The next core finds the reason in `engine.describe`, and the next Play goes on from
  there. Core has the only session, so there is nobody to send the notice to when it happens.
- The dispatcher looks for it at each tick. The real-time thread has no part in it.

These are all the ways in which playback or the process ends without a command of the user:

| What happens | Playback and exports | The process |
| --- | --- | --- |
| Core crashes or is ended, or its link ends | go on; after 5 s playback is held | stays |
| Core ends because the guardian sent it `session.shutdown` | core stops playback and cancels the exports | stays |
| The output fails | playback is held, exports go on | stays |
| The guardian sends audio `session.shutdown` | playback stops, exports are cancelled | exits 0 |
| The link to the guardian ends | the same | exits 1 |
| The process of the guardian ends | end with audio | ended at once by the job object of the guardian |
| Audio panics or crashes | end with audio | exits 101 after a panic, otherwise with the code of the crash |
| Audio hangs | end with audio, if it is ended | ended by the guardian only under `restart: onFailure` or in its own crash ([guardian.md](guardian.md), "A child that hangs") |
| Audio cannot start | there are none | exits 1 |

In these cases nothing ends the sound:

- Core hangs. It still has its session, so the 5 s do not begin, and no command of a window
  arrives. That lasts until the guardian ends core, which it does under the same conditions as
  for audio.
- The dispatcher of audio hangs. The threads that render and play need nothing of it for what is
  loaded, and nobody looks at the 5 s.
- The last window is closed. Core and audio live on without one.

When the application quits, the end of core ends the sound and the exports, but not the process
of audio. For that audio needs a `session.shutdown` of its own. The guardian sends none to audio
or core yet, so only the end of the guardian itself ends audio at once.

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
| `transport.stopAll` | From the guardian alone: stop the playback if the count of the Stops is new, and let core in after the first one. |
| `export.run` | Validate and accept immediately; render the named revision on a worker after earlier loads. |
| `task.cancel` | Accept only before an export's commit arbitration point. |
| `engine.describe` | Current epoch, revision, transport position, exports that run and the last ones that ended, and counters. |
| `engine.counters` | Engine underruns and suspected device starvation; other contract counters are zero or empty. |

Every other request on any link receives method-not-found (-32601), component
`audio`. This includes apply-edits, devices, audition, clocks, peaks
and imports. Other notifications are ignored. All dispatcher sends use
`SendWait::NoWait`. Dispatcher input is a bounded channel of 256 messages;
producers wait for room. As in core, only `NoRoom` drops are counted, per link,
and logged as `audio.sendDropped {role, pid, dropped}` at most once per 60
seconds. A send that fails because its link has ended is the normal end of a
session and is not logged; a message refused by a link that can still send logs
`audio.forwardFailed {role, pid, error}`.

## Loading and decoding

Before preparation, a project rate outside 8000-384000 Hz gets -32602 without
changing the project; for exports it is a load that failed. Tracks and clips are checked in graph order. For each clip,
open/read errors precede damage or unsupported-format errors, then a differing
sample rate is refused, then source bounds are checked. English load error
details identify the clip and path. Source start and length must be nonnegative;
their sum and timeline start plus length must fit `i64`; the source end cannot
exceed the decoded frame count. Zero-length clips contribute nothing.

A source that another program holds is waited for on the loader thread, for one
second in all per load, however many sources are held; the time for decoding does
not count. For five seconds after a load that waited in vain, loads try each open
once: core sends the whole project after each recorded group of edits, so a source
that stays held, or that may not be read, would cost each group a second, and the
loads would queue up. A source is opened once and decoded from that handle. An open that fails
with error 2 is not repeated, but logged as `storage.missing {path, os_error}`,
because security software that has taken a file away looks like this.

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
generation. In bypass, render takes the project at a block boundary; queued
blocks remain. On the resampled path a same-rate replacement enters at the next
512-project-frame feed, after audio already in the converter. A project rate
change starts a new generation: plain null reopens, while a device output or
diagnostic null form keeps its stream and replaces its render converter.
The position, project and source rate change under one render-lock hold. A rate
change ends an active tap. Small test sources load within core's ten-second
request limit; large files may take longer.

`utai-audio-decode::decode` takes an open file and returns its rate, one or two
channels, frame count and interleaved `f32` samples. Its format registry currently has WAV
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

Blocks contain 1-512 output-rate frames at the stream's channel count, plus raw
project-rate stereo source frames for the tap. Enabled loops split blocks at
the output-side wrap, including loops shorter than a block. Only playback that
starts before the loop end wraps; Play or Seek at or past it stays linear.
Playback-order stream frames keep increasing across timeline wraps. Loop wraps
do not change generation, and playback renders silence indefinitely past content.

A block carries its generation, timeline start, frame count, next position,
channel count, output rate and rational position phase. For an interior cursor
`k`, position is `start + floor((phase + k * fe) / fd)`. At the completed block
it is `next`, which includes the loop-start side of a wrap. Arithmetic uses
checked `u128` operations and saturates at `i64::MAX`. Bypass has phase 0 and
`fe = fd = 1`, giving the old `start + k` position.

For conversion, the reduced project/output rates are scaled by 128 for block
metadata. Rubato reads output frame `k`, discarded frames included, at
`(k + 1) * projectRate / outputRate - L / 2 + 1 / 128` project frames. The trim
discards the smallest `J >= 0` with `(J + 1) * fe >= (L / 2) * fd` for the
unscaled reduced rates;
the `1 / 128` term is retained exactly in the scaled phase. Source ranges tile
playback order from the generation start, with at most 2048 source frames per
block. Keeping an integer stream frame and a remainder, with coordinate
rebasing for long generations, avoids a growing numerator overflow.

While playing, position follows the latest frame handed to the output, rather
than the last audible frame. Until a generation has handed any audio over, its
start is the position. Paused, stopped and held positions are stored. A sequence
counter protects the generation/position pair with sequentially consistent
atomics, so readers cannot accept a mixed pair.

While it plays, audio tells core this position in `transport.position {epoch, frame}`, so that
core knows where the sound was if audio ends without a word. The dispatcher looks every 5 ms and
sends one 100 ms after the last, or after the last `transport.stateChanged`, but only if the
position moved. It does not wait for room. Every `transport.stateChanged` has the frame at which
its state begins, so what core heard before a Seek or a Stop no longer counts.

Commands echo `seq` in `{seq, accepted, state}`. Accepted answers precede
`transport.stateChanged` with that sequence, epoch and position; refusals send
no notice.

- Play starts at the current position, even without a project. A device output
  that is closed or failed is opened once first. Opening failure uses
  `AUDIO_OUTPUT_OPEN_FAILED {step, hresult}`; other unusable outputs, including
  a failed tap relaunch, use `AUDIO_OUTPUT_UNAVAILABLE`. A successful Play
  records its start for Stop and starts a new generation.
- Pause preserves the current position and changes Held to Paused.
- Stop returns to the latest accepted Play's start, initially zero. Seek does
  not change that return point; the backward move is an explicit seek under
  ADR-0008 item 19.
- Seek requires a nonnegative frame. It moves a held position and keeps Held,
  just as it keeps Paused; while playing it continues from the new position.
- SetLoop requires a loop; an enabled one needs a nonnegative start before its
  end. It preserves position and state, including Held.

The Stop of the report window ([report-window.md](report-window.md#stop)) comes from the
guardian as `transport.stopAll {stops}`, which counts the Stops of the run. If that is more
than audio knew, audio does what Stop does, also to a held playback, and sends
`transport.stateChanged` even if it had stopped already. The answer `stopped` says whether the
count was new. An export goes on. Every `transport.stateChanged`, also the one in
`engine.describe`, has the count, and a Play brings back the one that its window knew when the
user pressed. If that is less than the count of audio, the user has asked for silence since, and
audio answers `accepted: false` before it opens an output. A Play without a count is taken, and
no command changes the count.

Invalid Seek or SetLoop answers `accepted: false`. Pause, Stop, Seek, playing
SetLoop, output reopen, and a project rate change change generation. So does
every hold. The dispatcher publishes generation and playing
bit in one atomic value under the render snapshot lock before replying.

The render thread restarts at the generation start, rather than its discarded
render-ahead position. Before each write of at most 512 output frames the
device loop checks transport, drops stale queued or partial blocks and uses
silence when no current block is ready. A newer block causes another transport
load. Once queued audio is old, none of it is handed over beyond the chunk in
progress. What the device buffer already holds still plays: at most `B` frames,
about `B / rate`, the chunk in progress included. The Windows audio engine and
device add their own unmeasured latency after that. There is no extra drain of
old converter output: a new generation resets it and old ring blocks are dropped.

Every dispatcher tick checks output failure for devices and the diagnostic null
form. A playing transport holds at its last published position, logs the raw
HRESULT with `AUDIO_OUTPUT_LOST`, and sends a Held notice using the last accepted
command's sequence. The notice precedes the bounded tap finish. Held results,
notices and `engine.describe` retain that same `hold.error` until Play, Pause
or Stop changes the state. A hold without a core goes the same way. A non-playing
loss closes the output without a transport notice. The event timeout detector takes
at most 750 ms, plus a dispatcher tick; the coded notice is intended to arrive within
one second.

## Output and real-time rules

`utai-audio-device::OutputControl` returns the actual format, channel mask,
device buffer size, probe details and a Send real-time half. Open and Start
return a named step and HRESULT. Stop signals an event; control joins the device
thread and drops its half before Close releases the final COM references.
Creation, probing, Start, Stop/Reset during relaunch, and final release all
belong to one control thread. Device control joins the MTA through `MtaGuard`,
which also balances S_FALSE on that same thread. The output object itself need
not be Send and is constructed on control after its apartment guard.

WASAPI opens lazily at the endpoint mix rate. A float mix with 32 container and
valid bits and 1-8 channels is passed unchanged without AUTOCONVERTPCM. Otherwise,
or after a failed Initialize, a logged fallback uses stereo float at the mix
rate with AUTOCONVERTPCM and SRC_DEFAULT_QUALITY. A failed Initialize gets a
fresh client, with the Media category applied again before its Initialize.
Category failure is a probe result, not an open failure. Start stops and resets
the client, resets both events, prefills all `B` frames with silence and starts
the stream. Close stops and resets it after the join. Only one stream is open.

The endpoint half joins the MTA and MMCSS, trying the compile-time task name
"Pro Audio" then "Audio". Refusals are counted and logged by control, without
failing playback, once per launch only when both attempts fail. A successful
fallback joins Audio without a refusal count or log. Leave reverts MMCSS and
balances COM. Each wake waits on stop
first and the device event second. A 250 ms timeout probes padding; three
consecutive empty slices fail with `0x800705B4`. Events reset that count. An
event with padding zero adds one suspected starvation, and a full buffer waits
again. Available frames are the saturating difference `B - padding`.

Per wake, the only calls into the windows/wasapi crates are raw COM vtable calls
to GetCurrentPadding, GetBuffer and ReleaseBuffer. They retain the plain HRESULT;
the windows wrappers would build an error through GetErrorInfo on failure.
The sample copy is a byte copy, imposing no f32 alignment on the device pointer.
DeviceCalls is unsafe to implement: an acquired buffer must supply writable
memory for the requested frames at the stream's channel count until release.
Waits and MMCSS use windows-sys directly. The null backend retains QPC rational
absolute deadlines and its high-resolution waitable timer plus stop event.

All device-loop code lives under `src/rt/`. It never allocates, frees, locks,
logs or touches files or pipes. The ring is allocated once with 40 blocks and
contains finished output-rate audio. The render fill target in output frames is
`max(2 * B + 512, ceil(rate * 853 / 10000))`, capped at 19968, with the clamp
reported. Pushed minus released frames measures queued data. The device loop
peeks at a head block and commits it only when completed or discarded, avoiding
a full-block pop copy. A retained partial block is also committed on exit.

Malformed blocks count as stale: zero or more than 512 frames, mismatched
channels or output rate, more than eight channels, zero denominator, or more
than 2048 raw source frames. The fixed scratch buffer holds up to 512 frames at
the stream's channel count, up to eight channels. Each chunk is copied or
zero-filled there before writing, including idle and empty-ring silence. The
marked later live-mix insertion point remains a comment only.

The one rubato converter runs on the render thread before the ring; the device
thread only copies its finished blocks. Equal rates bypass it bit for bit for
finite samples within the sanitising range. Other rates use fixed 512-frame
stereo input chunks, preallocated staging and an output FIFO. The sinc length
is 256 when upsampling and scales by the project/output ratio when downsampling,
rounded up to eight taps. Oversampling is 128, interpolation Cubic, and the
window BlackmanHarris2. Cutoff is explicitly calculated from the base length.
Raw history has `2048 + L + 4096` stereo frames, and a block ends before a loop
wrap or before exceeding its source limit. Reset allocates nothing.

Sanitising replaces non-finite values with positive zero and clamps finite
values to +/-65536, retaining all in-range bits, including negative zero.
Mapping gives mono `(L + R) * 0.5`; endpoints with two or more channels get L/R
on channels 0/1 and silence everywhere else, including centre and LFE. Mask bits
normally make those front-left/front-right; a missing or unusual mask keeps the
same placement and is logged. There is no upmix. The raw tap precedes sanitising
and conversion, while export never meets this converter.

The render thread opts out of power throttling once and publishes the result
for `render.ecoQos`. It builds converters outside the render lock when the source
rate, output rate, channels or mask changes, then relocks and rechecks generation.
A build failure renders nothing until that key changes. Filling and pushing
one block happen under the snapshot lock, with a final generation check.

The loop counts completed blocks, stale drops, underruns, written and released
frames, and periods. Empty-ring silence counts as an underrun only after some
current-generation audio was handed over. Starvation comes from endpoint wakes
with padding zero. The dispatcher logs changed `rt.counters` at most every ten
seconds, adding starvation, framesWritten, paddingFrames and mmcssRefusals. Underruns and
starvation fill the contract counters; other diagnostics remain public atomics
and logs. Device failure stores an HRESULT and returns every owned half to
control, which checks completion every 10 ms, joins and closes on that thread.

Every control request waits at most three seconds. A late successful open is
halted and closed, so a later Play can try again; a late tap start ends the tap.
Startup and Open drop their answer receiver before logging a timeout, so an
answer arriving during that log write is also recognized as late.
Open timeouts use step `timeout`, HRESULT `0x800705B4` and their request serial.
An initial timeout logs serial 0 and starts with no output spec. Failed device
relaunches close the output and retain their HRESULT for the loss rule.
Tap start and finish check for an ended device thread first. A failure
observed while joining is logged as stream.failed, and a stored failure
prevents tap resume from starting the output again or clearing the error. Plain
null retains its failed-thread-start recovery path: a failed spawn returns its
closure's half and consumer to control where possible, reports resourcesLost
otherwise, and never waits for an absent recovery message. Tap-writer spawn
failure marks the tap broken and logs `tap.failed`. No thread-start error is
turned into an intentional process panic.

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
null device thread for sixty seconds on the 44100-to-48000 resampled path,
with the tap active and an unflagged drain, plus a positive control on the same
flagged thread. It also checks tap progress, written frames and released-frame
bookkeeping. It starts crash capture first, as the program does, because that
must cost the real-time thread nothing while no crash happens.
The ignored endpoint allocation test uses the same counting
allocator and tests consumption against QPC for sixty seconds. Its Trace-level logger observes nothing in this build: the
`utai-audio-device` log edge enables `max_level_off`, compiling every log macro
out. The lint and static level keep logging off the real-time thread; that
logger guards against the static level being dropped later.

## Tap and exports

The diagnostic tap starts with the first Play and ends with the following Stop,
Pause or hold, or process end. Shutdown and guardian-loss cleanup finish it before
cancelling exports, waiting at most 500 ms; control's shutdown finishes it as a
fallback. A device loss sends its Held notice before this bounded finish. If
the tap's Play cannot relaunch the device thread, Play is refused and the
recording ends at once.

When a current-generation block is completely handed over, the device loop
pushes that block's raw project-rate source frames to the tap. Dropped or partly
handed blocks never tap, nor does inserted underrun/idle silence. Source ranges
tile playback from the generation start even when output is resampled, so the
tap is before the converter (ADR-0008 item 20). It is float32 stereo at the
project rate, with ten seconds of sample-counted capacity even for short loops.
A writer thread drains it to streaming WAV; Stop/Pause finish, flush and sync
it before replying. Later plays do not tap. Overflow sets a flag and logs once;
the writer drains and finishes. A failed create, writer-thread start, write or
finish logs one `tap.failed` with `step` (`create`, `thread`, `write` or `finish`)
and numeric `osError` when the error has one. It marks the tap broken; later
steps do not log the same failure again. OS-supplied message text is never logged.
A create failure leaves playback running. A rate
change finishes an active recording at its old rate, without resuming it.

Exports accept WAV integer 16, 24 and 32 bits or float32. An existing task id or
four running exports returns `accepted: false`. Unsupported combinations, empty
ranges and oversized RIFF requests are application errors. Validation precedes
opening any file.

An accepted export inserts a barrier into the loader queue. It snapshots the
project of the last load before it; later loads cannot change it. If that load
failed, the task finishes failed with the error of the load; if the project is
not the revision that `export.run` names, it finishes failed with
`AUDIO_NO_PROJECT`. Neither writes a file. The project from before a failed load
may still play, but no export renders it, whatever revision it names.
Each barrier carries a process-unique job serial; stale or
repeated snapshots cannot start a later job reusing the task id. Cancelling a
job still waiting for its snapshot removes it immediately and sends cancelled
right after the answer; its eventual snapshot is ignored. Each worker renders the requested half-open frame range,
without looping, at the project rate in blocks of at most 512 frames starting at the
range's start, and looks for a cancel before each block. It uses `Encoder::write_frames` and runs independently of playback and devices.

Integer writing multiplies by `2^(bits-1)`, rounds half away from zero and clamps
to the signed range, with candidate no dither. Float output is unchanged and
unclamped. Integer16 uses PCM tag 1; integer24/32 use extensible PCM with matching
valid bits and mono/stereo masks 0x4/0x3. Float32 uses tag 3 and a `fact` frame
count. `WavWriter::finish` patches RIFF/data/fact sizes, flushes and calls
`sync_all`. Odd data sizes have a RIFF padding byte. Dropping unfinished writers
leaves incomplete headers and never panics. `file_size` checks the full header,
payload and padding against the maximum RIFF chunk size 4294967295.

Workers write `tempPath`, finish it, and rename it over `outputPath` with
`utai_storage::replace` ([storage.md](storage.md)) while it is still open, so that
there is no moment in which it is closed and has not got its name. A program that
has opened it all the same is waited for. Then they flush the new name. When only
that last flush fails, the export is in place and counts as completed, and
`export.flushFailed {path, os_error}` is logged. An export that fails leaves the
old file as it was. They never create output folders. A status compare-and-swap arbitrates commit
against cancellation immediately before rename. A running task accepts Cancel
only before that point; its answer precedes the cancelled notice. Failures and
cancellation remove the temporary file. Thread completion atomically changes the
status to ended and uses its previous value to decide whether cancellation won,
even if work failed concurrently. A thread-start failure uses `EXPORT_FAILED`
with fixed English text and the numeric OS error. An export that never ran has no
temporary file, so nothing is removed for one that is cancelled while it waits for a
load. Write/finish/rename errors always name the chosen `outputPath` in
`STORAGE_CANNOT_WRITE`, retaining the OS error.
Commit rename and cleanup removal wait for a file that another program holds, for
at most about one second ([storage.md](storage.md), "Waiting for other programs");
shutdown removals also respect its shared deadline. Each wait is logged as
`storage.held`. Persistent removal failures log `export.cleanupFailed {path, os_error}`.
Retries never run on the real-time thread. Progress is monotonic, at most once per
100 ms apart from its mandatory final update. Completed tasks send total frames
before `export.finished {completed}`. An output commit never passes through a
device or resampler.

The dispatcher keeps how the last 16 exports ended, as long as the process lives and
whether or not a core was there to hear it (`src/outcomes.rs`). The answer to
`engine.describe` has them after the exports that run, the oldest first, so the next core
can tell the user what became of an export that another one began. They get the room that
the exports that run leave of one message: a path can have 32767 characters, and
with an answer that is too long to be sent no core could take over. The oldest are dropped
for that. Four running exports always fit, as core and Windows take no longer path.

## Errors, logs and exits

| Code | Situation and parameters |
| --- | --- |
| `STORAGE_CANNOT_READ` | Source open/read or metadata failure; `path`, `os_error`. |
| `DECODE_CORRUPT` | Damaged input or a caught decode/load panic; `path` (empty for a panic outside a clip). |
| `DECODE_UNSUPPORTED_FORMAT` | Unsupported tag, channels or width; `path`. |
| `DECODE_RATE_MISMATCH` | Source rate differs; `path`, `file_rate_hz`, `project_rate_hz`. |
| `AUDIO_CLIP_BEYOND_SOURCE` | Negative/overflowing source bounds or end beyond source; `path`, `source_frames`. |
| `AUDIO_PEER_REFUSED` | Role, PID or occupied admission place; `role`, `pid`. |
| `AUDIO_OUTPUT_UNAVAILABLE` | Other refused Play cases, including a closed null output or failed tap relaunch; no parameters. |
| `AUDIO_OUTPUT_OPEN_FAILED` | Device opening or Start failed, or control timed out; `step`, `hresult`. |
| `AUDIO_OUTPUT_LOST` | An open stream failed; a playing transport holds; `hresult`. |
| `AUDIO_CORE_AWAY` | Playback was without a core for `seconds` and is held. |
| `AUDIO_NO_PROJECT` | An export names a revision that is not loaded, and the last load did not fail; no parameters. |
| `EXPORT_FORMAT_UNSUPPORTED` | Unsupported container or integer/float width; `format`, `bit_depth`, `sample_format`. |
| `EXPORT_RANGE_EMPTY` | Negative start or start at/past end; no parameters. |
| `EXPORT_TOO_LARGE` | RIFF chunk size overflow; `limit_bytes`. |
| `STORAGE_CANNOT_WRITE` | Temporary-file write/finish or target rename failure; `path`, `os_error`. |
| `EXPORT_FAILED` | A caught export rendering panic, a worker thread-start failure, or a commit still running 1.2 s after the cleanup deadline; no parameters. |

Protocol framing, negotiation and validation use the existing IPC codes.
Application errors use `RpcError::application`; an invalid project rate uses
-32602, and unimplemented requests use -32601. Protocol choices also refuse an
export bit depth of 8 before dispatch, and permit only the declared containers.

Log files are `<instance>.<run8>.<n>.jsonl`, numbered as [guardian.md](guardian.md)
says. The first line of a start is `audio.started`;
normal termination ends with `audio.exiting {exitCode}`. Events include `link.stats`,
`stream.deferred`, `stream.open`, `stream.openFailed`, `stream.closed`,
`stream.unavailable`, `stream.failed`, `stream.lost`, `stream.mmcssRefused`,
`render.converter`, `render.ecoQos`, `audio.loaded` (debug,
revision, clip count and decodedFiles), `audio.loadRefused` with its code,
`audio.sessionAccepted`, `audio.sessionRefused`, `audio.sessionEnded`,
`audio.coreAway` (playback is held without a core: `frame`),
`transport.stopAll` (a new Stop of the report window: `stops`, and the `state` and `frame` that
it ended), `transport.oldPlay` (a Play from before it: its `stops`, and the `newest`),
`export.started` (task id and revision), `export.ended`, `audio.shutdown`,
`audio.guardianEnded`,
`rt.counters`, `tap.overflow`, `tap.failed`, `listener.acceptFailed`,
`audio.forwardFailed` (guardian heartbeat failure, a session pump that cannot
start, or a message refused by a link that can still send), `audio.sendDropped`
(counted `NoRoom` drops with role and pid), `export.cleanupFailed` (path and OS
error), `export.commitUnfinished` (task id), `export.flushFailed` (path and OS
error), `storage.held` (a file that another program held: `path`, `tries`,
`waited_ms`, `os_error`, and in `ok` whether it came free in time),
`storage.missing` (path and OS error of a source that is not there),
`audio.failed` for startup/link failures, `shutdown.level`, and `crash.capture`,
`crash.channelFailed`, `audio.panic` and `crash.panicDump`. Program text and keys are ASCII English; values remain unchanged.
The real-time thread never logs.

Output HRESULTs are formatted as `0x` plus eight upper-case hex digits, always
as a string in a field named `hresult`. Win32 errors 1-65535 are converted with
`0x80070000 | code`; zero stays zero and existing HRESULTs pass through.
Wasapi errors other than its Windows variant use the candidate `0x80004005`.

Each device `stream.open` includes every probe, even when it failed: kind,
endpoint choice and serial; endpointId, friendlyName, formFactor, bus and
bluetooth; driverProvider and driverVersion; mixFormat, streamFormat,
streamFlags, fallback and category; defaultPeriodHns, minimumPeriodHns,
streamLatencyHns; sampleRateHz, channels, channelMask, bufferFrames and
periodFrames; mmcssTask and mmcssResult; rawSupported, effects and
spatialMaxDynamicObjects; backend and windowsBuild; fillTargetFrames,
fillTargetClamped and openMs. The backend value identifies wasapi 0.28.0 and
windows 0.62.2. Unknown probes say `unknown (HRESULT 0xXXXXXXXX)`; absent
properties say `unknown (absent)`, and unexpected types `unknown (type <vt>)`.
MMCSS still pending after 200 ms says `unknown (pending)`. The engine adds its
MMCSS, fill-target and elapsed-time fields to control-side device probes.
Friendly names and other values in `f` retain Unicode; event, message and code
remain fixed ASCII English. Logger sorts the field keys.

Null `stream.open` retains kind, sampleRateHz, channels and periodFrames, adding
bufferFrames, channelMask and fillTargetFrames; the diagnostic form adds fixed.
`stream.openFailed` carries serial, endpoint, step and hresult, with
`AUDIO_OUTPUT_OPEN_FAILED`. A failed spawn first logs `stream.failed` with
`AUDIO_OUTPUT_UNAVAILABLE`, fixed English reason, numeric `os_error` and
resourcesLost; a lazy Open then logs its
`stream.openFailed` at step `thread`. Under the null policies, a failed
spawn writes only `stream.failed`. A lost ring consumer writes
`stream.unavailable {kind: "null", resourcesLost: true}` under the null
policies; a lazy device Open writes `stream.openFailed` at step `resources`
with its HRESULT. Under the null policies, a failed start of the output while
opening writes `stream.unavailable {hresult}`.
Other ended-thread `stream.failed` lines
carry only hresult. `stream.lost` records hresult, state and frame with
`AUDIO_OUTPUT_LOST`. `stream.closed` reports the late request's serial and reason.
Converter lines record source/output rates, channels, mask, bypass/sinc kind,
sinc length, trim and fill target; power-throttling results are off or unknown
with an HRESULT. MMCSS refusal lines carry the last failed MMCSS call's
HRESULT. Each launch increments mmcssRefusals once only when both task
attempts fail (outcome refused); joining Audio after Pro Audio fails is
reported as Audio with result ok and emits no refusal line. mmcss_error
retains the last failed call's HRESULT even after a successful fallback.

The panic hook logs `audio.panic {message, location, thread, dump}` without
exiting. `unwind::caught` is the common helper around loading, decoding and export
rendering. Its panics become the errors above, and it marks its work as a
recoverable region, whose panics ask for no dump
([crash-capture.md](crash-capture.md)). `unwind::outer` is around the entry of
each thread that audio starts and marks nothing; a panic there asks for a dump,
logs `crash.panicDump` and exits 101. The two threads of each connection belong
to utai-ipc and have no `outer`: a panic there asks for a dump as well, but it
ends only the connection, and one in the check of a hello only refuses the
hello.
Configuration/startup/guardian loss exits 1; shutdown exits 0. Audio does not
end while the dump of a panic is on its way, and if that panic is one that ends
audio, the exit code is 101 and not that of the shutdown. There is no
panic-abort profile.

## Candidate values awaiting evidence

| Candidate implemented | What will settle it |
| --- | --- |
| Real-time module set `crates/utai-audio-*/src/rt/**/*.rs` | Review of future live-bus calls and continued allocation measurements. |
| Project stereo and output interleaved `f32`; no dither | Golden render corpus and future channel/encoder requirements. |
| PCM16, extensible PCM24/32, float32 with fact headers | Interoperability with supported WAV consumers. |
| Header-based damage/unsupported classification | Malformed WAV corpus and decoder upgrades. |
| Default, null, endpoint-id and diagnostic fixed-null output forms; diagnostic absolute tap path | Launch-plan and diagnostic-tool integration. |
| Null initially 48000 Hz stereo; period and device buffer both 512 frames | Headless timing measurements; this is not a project default. |
| One system-random nonzero epoch per process | Restart and clock consumers. |
| Core admission, diagnostic test admission, sole place | Core reconnection and supervision policy. |
| Playback goes on for 5 s without a core | Crash drill and the times of a restart of core. |
| Whole-file cache by canonical path, size, last-write time, current-project retention | Disk streaming, memory accounting and source replacement tests. |
| Refuse differing source rates | Import/cache rate-conversion design. |
| Frame-derived fades, ordered buses, gain cap and balance pan | Listening tests and golden mixes. |
| Position follows frames handed to output | Clock and latency integration. |
| Core hears the position every 100 ms | How well the transport comes back after a restart of audio. |
| Stop returns to latest Play start | Transport UX and explicit-seek semantics. |
| 512-output-frame blocks, 40 ring blocks | Measured latency, underruns and later Hold policy. |
| Counter log interval ten seconds | Reporter and glitch-notification integration. |
| Float32 stereo tap at project rate, ten-second capacity, one recording | Diagnostic capture and overflow measurements. |
| Four concurrent exports | Resource accounting and cancellation measurements. |
| Export barrier after all earlier loads | Core task ordering and reconciliation tests. |
| Progress at most every 100 ms, plus final | Task/UI update costs and throughput. |
| Unrecoverable outer panic exit 101 | Crash drill and guardian end classification. |
| Other wasapi error variants map to `0x80004005`; inactive endpoint to `0x88890004` | Endpoint/error corpus and loss classification. |
| Default masks for 1/2/4/6/8 channels are 0x4/0x3/0x33/0x3F/0x63F; other counts use zero | Endpoint-layout corpus. |
| Accept 1-8 mix channels | Multichannel endpoint measurements. |
| Wait slices 250 ms, three consecutive timeouts, with a padding probe on each timeout | Loss drills, false positives and detection latency. |
| Sinc base length 256; downsampling length scales with ratio | Filter and release-throughput evidence. |
| Sanitising clamp +/-65536, replacing non-finite samples with positive zero | Mix headroom and robustness corpus. |
| Explicit cutoff from the base length rather than the scaled length | Passband, stopband and listening evidence. |
| Fixed 512-frame converter feeds and FIFO of maximum output plus 512 stereo frames | Allocation, reset and source-tiling evidence versus resizing each chunk. |
| At most 2048 raw source frames per block; history 2048 + sinc length + 4096 frames | Extreme-ratio and loop/history corpus. |
| Control waits at most 3 s; initial timeout returns no spec and logs open failure at serial 0 | Startup and slow-output drills. |
| Dispatcher logs Open timeout; late success is halted and closed with its serial | Timeout/race drills. |
| Failed device-thread spawn logs failed then openFailed at step thread | Failure diagnostics and operator review. |
| MMCSS outcome wait 200 ms, polling every 5 ms | Scheduler and refusal measurements. |
| Bluetooth from case-insensitive BTHENUM, BTHHFENUM or BTHLEDEVICE bus; unknown bus remains unknown | Endpoint property-store corpus. |
| Empty property values are unknown (absent); other types are unknown (type value) | Windows property-store corpus. |
| Loss rule also covers the diagnostic fixed-null form | Headless loss drills. |
| Loss notice uses the last accepted command sequence | Core and UI notice reconciliation. |
| Loss notice precedes bounded tap finish | Slow-storage loss-report deadlines. |
| Held results, notices and descriptions retain the loss hold error | Transport consumers and recovery UX. |
| Endpoint id has 1-512 printable ASCII characters | Real endpoint-id corpus and launch integration. |
| Invalid output syntax uses the common output-argument error; null-prefix values without diagnostics use the diagnostic-off error | Command-line tooling. |
| Diagnostic failure wake count 1-100000, playing wakes only, once per process, HRESULT 0x88890004 | Loss-path tests and diagnostic tooling. |
| Open-failure endpoint value null for all null forms | Log consumers. |
| New debug converter tests are sized below 20 s per test | Slow debug-build timing. |
| Phase maximum absolute error 1e-4; stopband attenuation at least 80 dB | Golden signal corpus and filter review. |
| Device content tests use track gain -40 dB, except silence, constant-source allocation and the explicit tone test | Console listening safety and test audibility. |
| Fifty open/start/stop cycles allow handle growth at most 16 | Repeated device runs. |
| Loopback stop-tail threshold -60 dBFS (the tail limit (B + 512) / rate + 50 ms is fixed, see Known gaps) | Measurements on further output devices. |
| Manual process loss-drill watchdog 240 s; Play every 2 s for at most 120 s on restoration | Owner-attended loss drills. |
| Device consumption within 0.2% of stream rate over 60 s | QPC/device-clock measurements. |
| Release converter throughput at least 5 times real time | Optimized throughput test; its result decides the sinc base length. |

## Known gaps

- No suspend handling or device picker: endpoint ids are command-line only,
  with no `device.*` requests. Null remains a timing sink. There is no source
  rate conversion, so export remains at the project rate.
- No engine Hold for audio that is not ready, two-second read-ahead, parameter
  ramps, apply-edits, live voices, metronome, audition, preview, clock records
  or level meters. The live bus and that Hold are not designed: a live bus
  cannot share the render thread's resampler, and a copy-only device thread
  cannot fade on an empty ring.
- No voice has a state of its own yet. Once one has, a load of the same project
  must not end it (ADR-0008 item 16 speaks of the voices of the previous project):
  every core that takes over sends its project once more.
- Sources decode whole into memory without a deadline or cancellation path
  (ADR-0008 item 32). Large loads can exceed core's ten-second request timeout;
  whole-file allocation exhaustion is not recoverable. Exit uses a short loader
  join deadline rather than waiting indefinitely.
- Pause, Stop, playing SetLoop, a hold without a core and reopen can read position before
  the device loop sees the new generation. Stored position can lag by one chunk
  of 512 output frames, about `512 * fe / fd` project frames, which may repeat
  on resume. Clock integration remains later work.
- Rendering examines every clip for every frame; selecting relevant clips once
  per block is later work. A load reaches the device after up to the fill target
  plus one block and the converter's delay and queued output. It is heard after
  the device buffer and the unmeasured latency of the Windows audio engine and
  device, rather than the two blocks of ADR-0008 item 17. Clip edges without
  fades remain hard cuts.
- Counters are logged at most every ten seconds rather than published at 10 Hz
  as ADR-0008 item 8 asks. No glitch notice is sent. Blocks, stale drops and
  heartbeat have no dedicated contract counter fields; clock counters remain
  zero and rebuild reasons remain empty.
- Of ADR-0020 items 10-16, only items 11-13 have a minimal implementation.
  Every loss is AUDIO_OUTPUT_LOST with the raw HRESULT and no classified reason.
  There are no Windows notifications, automatic reopen, back-off, Retry action
  or Use system default offer after a chosen endpoint is lost. Playback holds
  after a format change or loss until the next Play.
- For ADR-0020 item 10, each default-mode open resolves the default again. A
  Play after loss can therefore open another endpoint without a notice naming
  it. An already open stream does not follow a default-device change.
- A playing loss, including exclusive takeover, holds at the frame after the
  last frame handed over, rather than item 14's last audible frame. Audio handed
  over but unheard is skipped on resume. Nothing retries once per second after
  a takeover. Items 15 and 16 have no sleep handling or stall watchdog.
- Item 12's 500 ms for a specific endpoint is not met: detection can take 750 ms
  plus a dispatcher tick. Item 7's visible MMCSS degradation is only logged and
  counted, without UI. Item 8 opts out of EcoQoS on render only, not exports.
- Items 17 and 18 are partial: category Media, never Communications, and a
  Bluetooth flag in the open line. There is no ducking opt-out, session display
  name, session volume/mute/redirect watch, Bluetooth hint, latency offset or
  hands-free detection.
- Item 19 reads driver provider/version from the endpoint property store,
  not the parent device node; they may be absent. Spatial sound is represented
  only by maximum dynamic object count, not its enabled state.
- The stop-tail limit (B + 512) / rate + 50 ms is the acceptance bound of the
  loopback stop-tail test and of the drill kit's tail rule
  ([drill-kit.md](drill-kit.md), rule 5). It is derived from the buffer and the
  rate with an allowance for downstream latency, not fitted to measurements. On
  one desktop output (48000 Hz, B 1056, P 480) this test measured 41.5 ms by
  packet timestamps and the drill kit 18 tails of 34.4 to 41.7 ms, against
  82.7 ms; no other output device has been measured.
- Removing or disabling an output in use has not been tried on a real device:
  the two loss drills are written but not run. Loss handling is tested only
  with fakes and the diagnostic null form.
- The stream keeps running while idle; its Modern Standby effect is unhandled.
- Resampling is costly in unoptimized builds: the supplied measurements are
  about 2.3 times real time at 44100-to-48000, but only about 2700 output frames
  per second at 384000-to-8000. The ignored release test measured 298 times
  real time at 44100-to-48000 and 45 times at 384000-to-44100, its slowest
  pair, on one desktop.
- Exports are WAV only and refused above the RIFF limit; RF64 and W64 of
  ADR-0008 items 10 and 34 remain future work. Integer32 loses precision in
  float32, and float64 sources are cast down.
- A rate change ends an active recording; multi-rate diagnostic capture is open.
- The guardian reports a dispatcher that sends no heartbeat for
  `heartbeatTimeoutMs` ([guardian.md](guardian.md)). A control thread that is stuck
  while the dispatcher goes on is not seen.
- Exit can exceed shutdown deadlineMs by up to 1.2 s for a committing export,
  plus the 200 ms minimum drains of session links and session.done and 100 ms
  loader/render joins. The guardian allows for this: it gives audio 4 s and ends it
  after 6 s ([guardian.md](guardian.md)).
