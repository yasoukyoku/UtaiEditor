# Headless process harness

`utai-harness` is an unpublished test library and the `ipc-bytes-smoke` program.
Product crates cannot reach it through normal or build dependencies. Existing
process test supports remain independent. The library uses their retained
process handles, watchdogs, saved-message queues and numeric log rotation
patterns, with errors instead of assertions.

## Library and ownership

`RunFolder::create(parent, deadline)` requires an explicit parent. It creates
one exclusively named `h.<run8>` app root, whose name has the first eight digits
of the run id, with a `harness.marker` naming its creator and the whole run id.
There is no system temporary-folder default.

The parent may have at most 70 bytes in UTF-8, or `create` refuses it and makes
nothing. A socket path has at most `CRASH_SOCKET_MAX_BYTES` (107) bytes, and
the crash socket of a run lies at `<app root>\data\temp\c-<run8>.sock`: 26
bytes after the app root, whose own name takes 11 with its separator. The prefix
of an extended drive path does not count; a network path counts in its extended
form, `\\?\UNC\server\...`. Rust tests take their parent from
`tests_parent`: the folder named by `UTAI_HARNESS_RUNS`, or else Cargo's
temporary folder in the target folder. If the target folder is too deep, set the
variable to a short existing folder. An app root that a caller names itself is
not checked, by `create_at` or below; keep it at 81 bytes or less.

A caller can instead supply an assembled root with `RunFolder::assembled`, or with
`RunFolder::assembled_at` for a given run id. That adds
`harness.<run>.plan.json` and an exclusive `media.<run8>` folder; a media folder
that exists already is refused. It never overwrites the assembled root's plan,
clears that root, or removes it. Source, tap and export files belong only to
the new media folder.

One thing in an assembled root does go: `data\recovery`, the folder of the command
journal ([core.md](core.md), "The command journal"), so that a run begins without the
document of the one before it. It is removed before each run, but only if the header
of every journal in it has `"test":true`, the sign of `doc.newTestProject`. The lock, the
mark of an opening (`replay.mark`), an unfinished new journal and the records in `exports`
([core.md](core.md), "Records of exports") go with them. If
another file is there, the run does not begin and nothing is touched: somebody may
have worked in that root by hand. The message names the file; move `data\recovery`
away then. Changes that somebody made by hand to the project of a test go with it.
While a core holds `data\recovery\lock`, nothing is touched either: the harness waits up
to 5 s for a core that is still ending, and then says that UtaiEditor may be running.

`Program` describes an executable, role, instance, arguments, environment,
connection participation, readiness timeout, ready event, start event and log
name, and optionally the entry's `restart` and `heartbeatTimeoutMs`, which are
written only when set. The list order is the guardian's launch order. Executables are absolute
or relative to the app root; the harness does not copy them. A shell can use
`connects: false` while still requiring its own ready event.

`PreparedRun` generates the id before startup and writes the exact plan it
starts. Its `PreparedStart` exposes the executable, arguments, quoted Windows
command line, complete filtered environment, current directory and two stream
files. `start_with` accepts an alternate launcher returning an owned process
handle and pid. Later operations have no dependency on `std::process::Child`.
The standard launcher uses `CREATE_NO_WINDOW`, null stdin and captured stdout
and stderr. It removes inherited `UTAI_*`, `WEBVIEW2_*` and `COREWEBVIEW2_*`
variables without regard to case, adding `UTAI_DIAG=1` only when requested.

Startup requires `guardian.started`, every planned `proc.ready`, and every
declared child ready event in that child's own log. Diagnostic mode is checked
in guardian, core and audio start events. A plain build produces an error with
the diagnostic build command. Guardian failure, child start failure, readiness
timeout, early child exit and guardian exit end the wait immediately. Early
child exits include the stdio basename and a plain-build hint. A wait for a
line in a child's log ends early when the guardian logs that child's
`proc.ended`, or when the guardian exits. Either way the log is read once more
first, so a line written just before the end is still found.

`Client` connects as `test` with its real pid and process creation FILETIME.
It supports any generated RPC method. An eager reader thread takes events and
stamps them with `QueryPerformanceCounter`; calls and notice waits return the
stamp as well as the decoded value. Notices encountered during a call remain
in arrival order. A missing pipe is retried within the deadline; hello refusal
is returned immediately. Deadlines are absolute and shared by sub-operations.
Errors identify the step, expected event or answer, elapsed time and limit.
OS failures expose the call and number, never localized OS text.

All process-ending calls are confined to `src/end.rs`. A process is ended
through the exact handle returned by its launcher, or through guardian
`diag.kill` with pid, creation time and an optional exit code. Giving up and the overall
watchdog end the guardian through its retained handle. Only guardian holds its
job. The harness never opens, creates or duplicates a job handle, or opens a
process with a right to end it.

`HeldMembers::capture` refuses incomplete `diag.jobMembers` answers with any
`skipped` entry. It opens each observed identity once for query and
synchronization, verifies creation time through that handle, and waits for two
consecutive identical membership answers. It retains earlier observed members
too. A member that Windows reports as gone (`ERROR_INVALID_PARAMETER`), or that
has already ended, is left out; any other open failure is an error with the
call and number. A pid whose process has another creation time is not held:
its member may have ended and left the pid to another process, so the next
round opens it again. Only an identity that still differs in both answers of
the final stable pair is an error. `capture_with` takes the opener, so tests can
make it fail. `ExpectedProgram::new` requires the exact held image count and
every one alive. `ExpectedProgram::at_least` permits additional ended helpers,
while requiring the minimum count still alive. Both are checked during capture
and directly before ending guardian. `guardian_and_members` ends guardian, waits
for its handle, then checks all retained member handles against one
ten-second deadline. The report lists all held identities and every survivor;
it never reopens a pid after the end.

This cannot see three kinds of process: one started after the last membership
answer, one that left the job, and a child that the guardian was creating when
it was ended. The guardian creates each child suspended and already inside its
job, so the job ends such a child together with the guardian. The harness holds
no handle to it, however, and cannot confirm that it ended. The start controls
in the tests therefore put the failing child last, so that the guardian starts
nothing after the event that makes the harness end it. The independent drill kit
adds a process scan. An empty or already-dead required set cannot prove
successful containment.

## Media and log judges

The source is stereo float32 at 48000 Hz. SplitMix64 supplies signed 24-bit
integers, multiplied by exactly `2^-29`. Peak is at most `2^-6`; zero is
positive. If a generated stereo frame repeats its predecessor, the right
integer's low bit changes, guaranteeing different neighboring frames. The
16-frame checksum is `fcd4c346`: FNV-1a starting at 2166136261, XORing each
sample bit pattern's little-endian bytes and multiplying by 16777619 modulo
`2^32`. The fixture is written with `utai-audio-wav`.

The judge reads WAV itself and does not use the engine's decoder. RIFF size,
float32 stereo format, byte rate, block alignment, fact frame count and data
length must agree with the complete file. Unfinished headers and truncated
chunks fail. Each header check has its own message, and a header whose sizes
point past the file is an error, never a panic. Export must preserve rate,
frame count and every sample bit.
Tap comparison follows consecutive source frames from each declared start.
It finds the seek boundary by matching the next start, rather than assuming
the command takes effect immediately. Both smoke parts require at least 48000
frames. Beyond the source, only positive zero is accepted. Errors identify
part, file frame, expected source frame, channel and expected/actual bits.

Logs rotate numerically, so index 10 follows 9. That is the order of time: a
later start of the instance in the same run begins above the highest index of
the earlier ones, also where the bound of their chain freed lower numbers. A
file that a log deletes between the listing and the read is left out (Windows
reports OS error 2 for it). On a file system without POSIX deletion, such as
FAT32 or exFAT, a file whose deletion is still pending gives OS error 5 instead,
and the read fails with it. Only complete live lines are read. A complete non-object JSON line is an error with file and line number.
A final incomplete line is an error unless that process was ended externally. At
the end of a file before the last one it is also allowed if the next file with a
whole line has the `pid` of another process: then the instance was started again.
While no later file has a whole line, the rule of the last file applies. Two
starts of one instance that write at the same time are not told apart, so a file
that its own process rotated may then end in half a line without an error.
Each declared process must have a nonempty log starting with its named event.

ADR-0013 item 17c makes the text that a program writes itself English and leaves
data values as they are. The audit checks what that item calls the program's
own text: `evt`, `msg`, `code`, `role`, and top-level keys of `f`. It uses
precisely the Han/kana ranges in `tools/ci/_policy.py`. Values in `f`, including
nested keys, are data. Findings identify the key and `U+XXXX`, without printing
rejected text. A range check does not prove that a sentence is English.

The audit also checks the form of each line ([logs.md](logs.md#a-line)): a
`lvl` other than `error`, `warn`, `info` and `debug` is `LOG_LEVEL`, an `evt`
without exactly two parts is `LOG_EVENT_NAME`, and a line over
`LOG_LINE_MAX_BYTES`, as serde_json writes it again, is `LOG_LINE_TOO_LONG`.

Guardian's captured stdout and stderr, and core/audio stdio files, must exist
and be empty. For a shell, captured `out ` or `err ` lines containing a JSON
object with `evt`, or an object-looking line cut by guardian, fail, with or
without the time at which the guardian read them in front. Other
browser-engine lines are data. A line that the core or audio logger cannot
write is counted in `lost` of its next line, and the first failure is reported
once on stderr, which lands in the stdio file and so fails the audit; the line
itself cannot be recovered.

## Byte verdict

The JSONL adapter reads every `link.stats`, regardless of which process wrote
it. Rules consume `CountedEnd` data, so another adapter can supply a third
source without changing rules or table output. Additional role pairs can be
added to the data table. One end counts both directions; counts at opposite
ends need not agree. Extra fields, including shell `generation`, are allowed.
Core's report for shell remains required even if shell's own report is optional.

Every required end and peer pid needs exactly one report. The verdict rejects
unknown role pairs, absent or mistyped report fields, invalid
`SessionStatsResult`, methods outside the exact allow-list, messages above their
ceiling, and missing or zero-message required methods. Real unknown method
names are checked as well as `<unknown>` and `<protocol>`. Uncounted frames,
uncounted bytes and panicked threads must all be zero. Both directions' total
body bytes must be at most five percent of `tap frames * 8` (ADR-0003 item 7a).
This also prevents many small allowed messages from carrying audio.

The table prints message/byte counts in both directions, largest message and
ceiling for each method. Per end it prints total bytes, budget, bytes per
second and `CONTROL_TRAFFIC_BYTES_PER_SEC`, currently 64000. The rate uses the
process's logged time span because final connection QPC is not logged. It is
a labeled reference figure, not a measured exact connection lifetime or an
additional verdict rule. The working traffic limit remains open. Unsent frames,
inbound waits and discarded events are recorded but not judged.

Ceilings were set from three ordinary real runs, approximately twice the
largest message after subtracting path text. Bases are at most 2048 bytes, except
that of `proc.ended`, and do not depend on source duration. Each path-bearing method adds a JSON path
allowance per path; the smoke uses the longest possible path in its media
folder, including the temporary export suffix. `diag.jobMembers` uses base 128
plus 320 bytes per member. Optional `session.done` and `session.shutdown` have a
source-derived 128-byte ceiling and were not observed in diagnostic-kill runs. The
shell link uses the same-method test-client measurements and is explicitly not yet
measured. Its `settings.get` and `doc.getSnapshot`, which no test client sends, have
room for a coded error: the page asks at its start, and core may not be there yet. The
snapshot also has room for a few tracks and for the two names of a file that core has
kept, which lie below the data root and not in the media folder of the allowance. The page
asks with `task.list` after each new link; the answer has room for a few exports. In both
messages about tasks an export whose audio process ended has the last lines of that process
and is longer than their rows. No run whose bytes are judged has one.

On the links of the clients of core (test, shell and a page), `transport.command` and
`export.start` have a base of 704 bytes: room for the coded error with which core
refuses a play or an export while audio stays off, for example 437 bytes with a
`PROC_START_FAILED` whose cleanup failed too. Those rows are not measured. The link
to audio keeps the measured 208 bytes, since core never sends that answer there.
Core begins each link to audio with `engine.describe`. Its answer has room for one
export that audio worked on for another core; the last 16 outcomes that it can also
carry are more than an ordinary run has.

The link of the guardian to audio always carries `transport.stopAll`, the first request
on it ([guardian.md](guardian.md), "What audio hears"), so a run without one is a
finding. Its link to core carries one only for a Stop that no audio process has taken.

The link of the guardian to core also carries what core hears of the other
processes ([guardian.md](guardian.md), "What core hears"); that to audio does
not. Their ceilings come from the source and are not measured. `proc.started` and
`proc.restarting` have about twice their largest body with instance names of five
characters and the largest numbers. `proc.ended` has 2048 bytes for its fields,
the 20 lines of `lastLogLines` with at most 8 KiB each, 30 bytes for the time
and the space in front of each ([logs.md](logs.md#captured-lines)) and 29 for
its prefix, both marks, quotes and comma, and the allowance of two paths for
`dumpPath` and `stdioLogPath`. Those two are absolute paths under the app root,
not under the media folder of the allowance, and a line that is no UTF-8 or that
JSON escapes can be longer, so an ordinary run should measure them. `proc.startAgain`
has no row: core asks for another start of audio only when the user does.

The harness requires no report of the guardian on its link to a shell; the
[drill kit](drill-kit.md) does. If there is one, it may carry the hello, the heartbeats
and the goodbye of the shell, its question `shell.windowsBefore` and its five
reports: `shell.ready`, `shell.pinCheck` with six paths, `shell.refused` with one,
`shell.rendererGone` and `shell.windows`. Their ceilings of 2048 bytes and the
allowance for the paths come from the source and are not measured. A window of the
slice page takes about 170 bytes of the lists of windows. The link may also carry the
`proc.ended` of a core that stays off, with the ceiling of the link to core.

| Method | Largest measured body | Base ceiling | Path count |
| --- | ---: | ---: | ---: |
| session.hello | 295 | 600 | 0 |
| session.heartbeat | 89 | 180 | 0 |
| session.done | not observed | 128 | 0 |
| session.shutdown | not observed | 128 | 0 |
| diag.jobMembers | 354 for two members | 128 + 320/member | 0 |
| diag.kill | 123 | 256 | 0 |
| engine.describe | 337 without an export; one with an export not measured | 2048 | 2 |
| engine.loadProject | 728 (560 without path) | 1120 | 1 |
| transport.command | 110; a coded error answer not measured | 208; 704 for a client | 0 |
| transport.stateChanged | 133 | 256 | 0 |
| transport.position | 93 | 192 | 0 |
| transport.stopAll | 74 | 160 | 0 |
| export.run | 629 (271 without paths) | 528 | 2 |
| export.progress | 150 | 304 | 0 |
| export.finished | 125 | 256 | 0 |
| doc.newTestProject | 333 (165 without path) | 336 | 1 |
| doc.changed | 79 | 160 | 0 |
| engine.status | 212 | 432 | 0 |
| export.start | 318 (150 without path); a coded error answer not measured | 304; 704 for a client | 1 |
| task.updated | 291 | 592 | 0 |
| settings.get | not measured | 1024 | 0 |
| doc.getSnapshot | not measured | 1024 | 2 |
| task.list | not measured | 2048 | 0 |
| proc.started | not measured | 304 | 0 |
| proc.restarting | not measured | 288 | 0 |
| proc.ended | not measured | 167068 | 2 |

The exact allowed and required method sets are in `verdict::table`, with sender
comments beside entries. To change a ceiling, establish the source of the new
traffic, measure three ordinary runs and explain the new bound. A red run is
not a reason to enlarge it. Neither audio payloads nor the leaking control
justify changing a ceiling.

## Running and interpreting failures

```sh
ipc-bytes-smoke --programs <target>/debug --runs ../smoke-runs --keep
ipc-bytes-smoke --programs <target>/debug --runs ../smoke-runs --audio <target>/leak-control/debug/audio.exe --keep
```

`--programs` and `--runs` are required. `--audio` selects another audio program;
`--frames` changes source length; `--keep` retains a passing run. Default length
is sixty seconds: the measured debug fixture-and-load steps were 0.71-0.91 s,
below the three-second threshold for shortening the default. Every audio start
uses `--output null`; no sound device or shell is opened. The overall deadline
is 120 seconds, and a step that hangs fails after 90 (`HANG`).

`<target>` is the Cargo target folder: `CARGO_TARGET_DIR`, otherwise `target` in
the repository. The folder of `--runs` is the parent of the run folder, so it
may have at most 70 bytes as an absolute path.

The program connects to guardian and core, verifies running audio and complete
membership, loads `wavPlayback`, plays about two seconds, seeks halfway through
the source while playing, records about two more seconds, stops, then exports
the whole project as float32 WAV. Task progress must never move backward and
must finish every frame with no remaining `.utai-partial` file.

Shutdown ends audio, waits up to five seconds for core's audio report, closes
the core client, waits for core's test report, and ends core. Other planned
clients are ended while core can still report them. Missing reports do not
abort shutdown: only a wait that reached its deadline lets it go on, and the
verdict finds the missing report. A lost final diagnostic answer is
proved by the retained core handle and matching `proc.ended` exit code.
Guardian must then exit zero itself. Final media, log and link judges all run.
Orderly ending skips another planned client only when guardian has already
logged `proc.ended` for that instance and pid. This lets a shell close itself
before audio and core are ended; its surviving core link is still awaited.
Tap failure/overflow and error-level events before shutdown are findings too.

Exit 0 means every check passed, 1 means findings, and 3 means checks could not
begin, such as invalid arguments, missing programs or plain builds, or failed
startup. The console table and `result.json` contain the same findings and
sizes, with run id, both tap lengths, step seconds, warn/error event counts,
the held members that survived the guardian, and the `leakSamples` field of
`audio.started` with its value whenever that field is present. They contain no
absolute path. Failed runs stay in their folder. Passing owned folders are
removed unless kept; a passing folder that cannot be removed stays, with a
warning on the console, and the run still exits 0.

`LINK_MISSING` asks for the surviving reporter's log and guardian's process-end
events. `LINK_CEILING` identifies the method and end. `EXPORT_BITS` and
`TAP_BITS` identify exact sample positions and bit patterns. `LOG_*` findings
identify basenames and line numbers. `STEP_FAILED` names the operation, expected
answer/event and deadline; later findings may be consequences of that failure.
`JOB_UNEXPECTED_MEMBER` names the image and pid of a job member other than core,
audio or a console host. `JOB_SURVIVOR` names the image, pid and start time of
a held member still running 10 s after the guardian ended, whether the run ended in
order or was given up; each survivor is reported once. A member that has its exit
code by then is none, even if Windows has yet to clear it up. The last thread of a
process does that at its own priority; in a web engine that is often a background
thread, and on a busy machine it took up to 13 s.
OS errors retain numeric call evidence. Logs remain available for local review.

```sh
python -I -B tools/ci/run_ipc_smoke.py --work ../ipc-smoke-work
python -I -B tools/ci/run_ipc_smoke.py --work ../ipc-smoke-work --runs <short folder>
```

`--runs` names a folder outside the repository for all run folders, and is made
if it is missing. It goes to the harness tests in `UTAI_HARNESS_RUNS`; without
the option, a value of that variable counts as named. If neither names a folder,
the tests use Cargo's temporary folder and the two smoke runs use WORK. The two
smoke parents, `r.<8 digits>.green` and `r.<8 digits>.control`, take up to 19
bytes, so a named folder, or else WORK, may have at most 51 bytes. The runner
refuses a parent that is too long before it builds anything, with exit 2.

This always builds diagnostic guardian/core/audio, test-child and harness;
builds only leaking audio in a separate `leak-control` target; builds the
harness tests with `diag-programs` under the build deadline and runs them
under the test deadline; then runs ordinary and leaking smoke checks with
retention. Only the expected leaking ceiling findings (and optional budgets on
those links) count as a successful control. Exit codes are 0 for success, 1 for
findings, and 2 when a step cannot run. Each step has a new output file and a
deadline. Output is printed after the step through path placeholders, without
waiting on an inherited output pipe. A timed-out step is ended through its
held process object; the runner warns that descendants may remain and does not
look for them. Only a completely successful command removes its two run trees.

The runner's findings (exit 1):

- `SMOKE_HARNESS_TESTS`: the harness tests with `diag-programs` did not build
  or failed; when they do not build, they are not run.
- `SMOKE_GREEN_EXIT`, `SMOKE_GREEN_FINDINGS`: the run with the ordinary engine
  did not exit 0, or recorded findings; its `result.json` names them.
- `SMOKE_GREEN_LEAK`: that run recorded `leakSamples`, which only the leaking
  engine writes, so the wrong `audio.exe` ran.
- `SMOKE_RESULT_EXIT`: the exit code in `result.json` differs from the
  program's own.
- `SMOKE_RESULT_PATH`: `result.json` holds a local path: the repository or its
  parent, the work, target or Cargo folder, or the folder that `--runs` or
  `UTAI_HARNESS_RUNS` names.
- `CONTROL_PASSED`: the leaking control found nothing, so the verdict missed
  the samples in a message.
- `CONTROL_WRONG_EXIT`: the control exited with neither 0 nor 1; 3 means its
  checks could not begin.
- `CONTROL_ORDINARY_BUILD`: the control did not record `leakSamples: true`, so
  it did not run the leaking engine.
- `CONTROL_UNEXPECTED_FINDING`: the control found something other than the
  expected ceilings and budgets, so it failed for a wrong reason.
- `CONTROL_FINDINGS`: an expected ceiling finding is missing, or repeated at one
  end.

A `result.json` that is missing, belongs to another run than the one named by
the folder's `harness.marker`, or cannot be read (`SMOKE_RESULT_MISSING`,
`SMOKE_RESULT_RUN`, `SMOKE_RESULT_INVALID`) is an operational error, not a finding, and the runner exits 2. A valid one has a
list of findings, an integer exit code and a list of survivors.

The independent [drill kit](drill-kit.md) now watches export folders and checks
temporary-name/rename ordering, including the state at completion. Its sound
judge and loopback recorder also cover evidence beyond the diagnostic tap,
and its `run` command checks real audible application playback.
The drill kit adapts shell page counters from `page.replaced` and
`window.closed` into counted ends, preserving absent fields as not reported.
It judges each page separately and adds a provisional shell-page rule without
changing the core-shell table. The drill kit's independent process scan finds
descendants and processes outside the job using pid/start-time identities and
whole app-root path components. The kit also has desktop enumeration and a
UIA driver, which drive the assembled windows on a real machine.

`Client::set_notice_observer` optionally collects evidence on the eager reader
before a notice enters its saved queue. The drill kit uses it to snapshot an
export folder at completion even while UI Automation is still invoking the
button. The hook sends no message and changes no existing arrival stamp or link count.
While its synchronous callback runs, later messages are neither read nor stamped.
Keep the callback short; the drill records the completion snapshot duration.
Callbacks must be prompt; a callback panic becomes a named client error.

`PreparedRun::launch_with` returns the owned guardian before readiness, and
`App::wait_started` applies the same startup rules separately. This lets the
drill retain a not-ready application, record APP_NOT_READY and explicitly end
and wait for its members before closing its desktop.

`smoke::orderly_end` returns `OrderlyEnd`: surviving identities and skipped
planned clients, each with instance, pid, creation time and logged exit code.
The caller judges those exit codes. The normal drill and headless smoke
expect zero; the browser refusal case expects one for its shell. A skipped
client's counted link still must appear. The observer snapshot callback only
lists its small export directory and queues that evidence; writing it is done
by the caller. Watch evidence records completedSnapshotSeconds.

`smoke::closed_end` is for a run whose main window the user closed. The guardian
ends core and audio by itself then ([guardian.md](guardian.md), "The end of the
program"), so it ends nothing: it waits for the guardian's exit zero, takes the
exit code of every planned program from the guardian's log and returns them as
`skipped`, and waits for members captured before the close. A program without a
`proc.ended`, such as one that was overdue, fails the step.

The drill checks guardian.started diagnostics before App::wait_started:
false is a build refusal with exit 3, with normal member cleanup and scan.
Its readiness allowance covers every planned child's readyTimeoutMs plus
fifteen seconds; the guardian alone enforces the limit of each child.
The first planned ending or timeout after guardian.started identifies failure.

The drill gives a polled page read the start deadline. Its two-second relay
window limits starting further reads, except for a last one that begins after
it, leaving an active driver's normal command limit intact. No successful read
means STEP_FAILED with the last driver error, rather than a judgement of an
invented empty reading.

The first-stopped observer reads and parses the whole audio log to freeze
first-Play stream evidence. This synchronous work delays later notice reads
and their arrival stamps, just as the export snapshot does. The first-Play
check records its duration in streamSnapshotSeconds; the measured stopped
notice itself keeps the arrival stamp taken before that callback.

The drill judges unreadable matching-name processes from either snapshot
even when OpenProcess prevented both start-time and image collection.
Its independent membership and tree judgements still run. Cleanup passes
the activity outcome and observed guardian status to the pure cleanup rule;
only successful activity leaving a running guardian adds a finding.
