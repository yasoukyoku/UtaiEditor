# Application drill kit

`tools/drill-kit` is a separate, unpublished Cargo workspace for checking the
assembled Windows application. Its direct dependencies are limited to the
harness, WAV, IPC and protocol crates, plus serde_json, wasapi, windows-sys and
windows, and static_vcruntime for its build script: its two programs, `slice-e2e`
and `shell-screen`, also have to start on a clean Windows
([building.md](building.md)). The windows crate is only for the interfaces of the
text services and of the capture of a window, which windows-sys does not have.
Its registry packages must already exist in the root lock with the same version
and checksum. Licence and source policies are compared as parsed TOML values.
The product workspace cannot reach a package in this workspace, through normal,
build, development, optional or target-specific dependencies.

The workspace runner is:

```sh
python -I -B tools/ci/run_drill_kit.py --work WORK
```

WORK is an external, command-owned folder. Each invocation creates new step
logs; it keeps previous logs and uses the same external Cargo target folder for
both workspaces. The diagnostic build always runs because a plain build can
replace programs in that folder. The runner checks formatting, all-target Clippy
with `diag-programs,machine`, diagnostic prerequisites, plain tests, `programs`,
one round of the crash matrix (see "Crash matrix" below) and cargo-deny. It never
runs `machine` tests. Timeouts and other missing
evidence are not successful checks.

Several tests create run folders with the harness, whose parent may have at most
70 bytes (see [harness.md](harness.md)). It is Cargo's temporary folder in the
target folder, unless `--runs FOLDER` or the variable `UTAI_HARNESS_RUNS` names a
shorter one outside the repository. The runner refuses a parent that is too long
before its first step. Unlike those of the harness, these tests leave their run
folders `h.<8 digits>` there even when they pass, about 650 MB for each full
run, and the crash matrix leaves `c.<4 digits>` with about 60 MB for each round.
Delete them when no run is active, above all in a folder that you named,
because that one does not go away with the target folder.

The library's application judges distinguish pass, finding and could not
judge. A finding is observed behavior that violates a rule; could not judge
means that evidence was unavailable or incomplete and never counts as pass.
Pure judges consume data and know thresholds. Thin machine adapters collect
data with bounded waits and preserve the failed call's numeric error.

## Sound evidence

The pure judge in `sound.rs` implements these numbered rules. The tail limit
of rule 5 is fixed (see [audio.md](audio.md)); the other values are candidates
checked on one real machine so far. None of them is a new product audio
requirement.

1. Frame level is the largest absolute sample over all channels. Windows are
   10 ms, with their largest frame level. Quiet is below 0.001 (-60 dBFS),
   following `endpoint_stop_tail_by_loopback` in the audio-device tests. Exactly
   0.001 is loud. Integer counter conversion uses the recorded frequency and
   preserves large values without first converting them to floating point.
2. The last second before writing the press must be quiet. Sound after the
   press but earlier than 100 ms before the playing notice cannot be attributed
   to the application. Either condition means could not judge. Driver return
   times play no part in the acoustic intervals.
3. Search begins 100 ms before the playing notice. The first loud window must
   begin at most one second after it. Between the first and last loud windows
   there must be no quiet window, and the last must end within 100 ms before
   the stopped notice. These are separate findings. Only windows beginning
   before stopped belong to Play. The first two channels must each be loud
   (one channel on a mono endpoint); all channels count for gaps and tail.
4. Fixture peak is at most 2^-6, from the harness's deterministic noise. A peak
   above 2^-4 in most Play windows is a level finding. Isolated high
   windows or high tail windows mean could not judge. The result records peak,
   its time and `stream.open.effects`. The factor needs real-device evidence.
5. Tail ends at the last loud frame, including sound returning after silence.
   Its limit is `(bufferFrames + 512) / sampleRateHz + 50 ms`, from
   the buffer/chunk discussion in [audio.md](audio.md), with allowance for
   downstream device latency. Equality passes. Tail, limit, buffer, rate and
   period are recorded. The limit is derived, not fitted: on one real machine
   (1056-frame buffer, 480-frame period, 48 kHz, limit 82.67 ms) 18 tails
   measured 34.4 to 41.7 ms, and a bound fitted to them would misjudge devices
   with longer downstream latency.
   A foreign tail frame makes the tail unattributable: the level check
   (`SOUND_FOREIGN`, or `SOUND_LEVEL` when most Play windows are high) records
   tail and limit, and `SOUND_TAIL` is omitted.
6. No packet is not silence. A judged interval needs packets without holes
   longer than 10 ms or timestamp/discontinuity flags, from one second before
   the press through `stopped + max(1 s, limit + 500 ms)`. Coverage records
   that span's end. A recording ending earlier is too short. All packets
   establish recording length; the first packet starting beyond the span
   closes a boundary hole only within the ten-millisecond allowance. Its
   flags, peak and tail are not judged. Wrong endpoint, absent or nonnumeric stream fields,
   more or fewer than one `stream.open`, stream loss/failure/closure, early
   recorder completion or a remote session mean could not judge. The rejected
   event names are preserved. A null output lacks endpoint evidence.
   Numeric validation includes the stream format/buffer/period, fill target,
   serial and open time, native default/minimum periods, stream latency and
   spatial-object count, following `stream_fields` and the endpoint probes.
   An `unknown (...)` probe is missing evidence, including a numeric probe
   that the tail formula itself does not use.
7. The first Play opens the device lazily. Its only acoustic question is
   whether a loud window occurred between playing and stopped. One passes,
   regardless of flags or earlier holes. None is a finding only with coverage
   of the last 500 ms before stopped; otherwise it is could not judge.
   This question requires a completed local recording of the endpoint in the
   run's first `stream.open`, and no `stream.lost`, `stream.failed` or
   `stream.openFailed` before its stopped notice. Failed prerequisites give
   `SOUND_FIRST_EVIDENCE`, naming each missing condition.

The recorder has its own MTA thread. It opens the default Console-role render
endpoint, captures shared float32 loopback at the endpoint format, and polls
every millisecond. It reports ready after the first packet-size poll, treats
silent-flag packets as zeros and retains all channels in memory. It changes
no device, volume or default setting. Stop has a two-second wait limit. The
collector itself contains no acoustic thresholds. For the
[tone without the mute](#without-the-mute) it records a process and those below
it instead, at 48 kHz in stereo; a `machine` test does that with a process that
plays nothing.
Errors after Start preserve collected packets and the failing call/status;
Stop and Reset are still attempted. An incomplete recording or a collector
that times out, panics or ends without sending gives `SOUND_RECORDER_EARLY`
and does not stop the remaining application checks. Recording write and sound
judgement errors also become their own missing-evidence checks.

```sh
slice-e2e record --seconds N --out DIR
```

N is 1 through 3600. DIR must be new. `loopback.wav` holds the first two
channels (one for mono); `packets.jsonl` retains all samples, arrival and device
stamps, flags, frame counts and levels. Device identity stays in local packet
evidence. Stdout contains packet/hole/flag counts and a peak for each second,
never device identity or an absolute path. Raw files stay outside the repository
because logs, recordings and endpoint probes can contain local data.

## Export-folder evidence

The watch implements the export commit described in [core.md](core.md) and
[audio.md](audio.md):

The harness client's eager notice observer snapshots the folder before a
completed notice enters its saved queue. This remains true when a UIA press
has not returned. Both the notice and the completed snapshot carry QPC stamps
in `watch.json`; a later caller-side snapshot cannot replace this evidence.

1. The basename `<target>.<first eight hexadecimal task-id digits>.utai-partial`
   must be added and then renamed to the target. Rename halves can arrive in
   separate reads. A target event before that rename, a removal/copy instead
   of rename, or any other filename is a finding.
2. At the completed notice, the target must exist and the temporary file must
   be absent. At the final snapshot only the target can remain. A later rename
   cannot repair a bad completed snapshot.
3. A watch not ready before the press, or a zero-byte read indicating overflow,
   means could not judge. No events never establish a pass.

`Watch` opens a directory for overlapped `ReadDirectoryChangesW`, watching file
names, sizes and writes. It is ready only after Windows accepts the first read.
After completion it submits the next read before parsing the previous buffer.
Stop cancels its own operation with `CancelIoEx` and waits at most two seconds
for completion. Errors retain call and numeric OS code. If cancellation cannot
complete, pinned buffers remain allocated so an outstanding kernel write cannot
access freed memory. An explicit failed stop is not retried by the destructor.

Real-file tests include direct target writes, copy/removal, wrong temporary and
intermediate names, leftover files, no write and a rename delayed 300 ms past
the completed snapshot. `programs` also watches an export by real diagnostic
guardian/core/audio using null output, then rejects the same events with a
different task id.

After the temporary-to-target rename, only Modified may name the target.
Removing it, adding it again or renaming it again is
`EXPORT_TARGET_REWRITTEN`, even if the final snapshot looks correct. A watch
that cannot start records `WATCH_NOT_READY` with its call and number and
export continues. Native status 1022 is lost notification evidence, hence
`WATCH_OVERFLOW`, like a zero-byte read.

## Process containment evidence

1. The pure judge intersects two Toolhelp snapshots, taken around the diagnostic
   job answer. Stable pid/start-time identities alone participate. Shell ancestry
   includes descendants of descendants; a process older than a supposed parent
   is excluded from that parent's tree because the pid may have been reused.
2. Independently, every image below the app root is found by whole normalized
   path components, without regard to case. Slash, extended and relative root
   spellings use the same pure normalization. The root list must include all
   caller-named programs at their required minimum counts. Empty is a finding.
3. Every stable tree/root identity except guardian must be in `diag.jobMembers`
   with its creation time. Unexplained extra members are findings; children of
   the plan and `conhost.exe` are explainable. Skipped identities or trouble
   reading a named program's image or the engine's images mean could not judge.
   The kit retains the failed call and number. The tree must include the shell
   and the requested minimum engine count, even if the root list looks complete.
4. Independent scanning continues until the root list is empty or the supplied
   deadline expires (the application runner uses ten seconds). The caller keeps
   the last list. An empty post-end list proves containment only when the same
   function and root named every required program directly before ending. A
   possible unreadable survivor is missing evidence. The harness's waits on
   earlier held handles remain necessary alongside this scan.

The adapter uses `CreateToolhelp32Snapshot`, `Process32FirstW`/`Process32NextW`,
`OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`, `GetProcessTimes` and
`QueryFullProcessImageNameW`. Snapshot handles and query handles are owned.
No query handle has a right to end a process. This closes the harness's gap
for late children and processes outside guardian's job (ADR-0002).

```sh
slice-e2e list --app-root ROOT
```

This prints stable shell-tree and app-root lists with relative image paths,
pids and creation times. No absolute local paths are printed. `programs`
exercises real descendants and a separately started child from a copied run
folder, proves the job omission, and ends that child only through its start
handle before proving that the root scan is empty.

## Desktop and window evidence

1. A hidden desktop is created on the process's window station with only
   `DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS`. Its name includes the run id.
   The caller's desktop handle is captured with `GetThreadDesktop` before
   creation; both `UOI_NAME` values are recorded and must differ. The kit never
   switches the visible desktop. It restores the calling thread's original
   association with `SetThreadDesktop`, so the kit itself cannot keep the hidden
   desktop busy or change which desktop a later run regards as its own. This
   does not activate a desktop. Keep the new handle until the run has ended.
   One exception: the `stacked-reload` case places one shell window over
   another and the clock cases place theirs beside each other, and window
   messages do not cross desktops. A short-lived kit thread
   opens the hidden desktop by name with
   `DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS`, attaches itself with
   `SetThreadDesktop`, moves and reads the windows, returns to its own
   desktop, closes the opened handle and ends. It activates no window and no
   desktop, and the kit's other threads stay on the caller's desktop. Two
   cases are left open. If the return to its own desktop fails, the thread
   ends while still attached, and the opened handle, which belongs to the
   process, stays open until the kit's process ends; the failed call is
   recorded. If the thread gives no result within five seconds, the round goes
   on, and the thread may stay attached to the hidden desktop until its call
   returns.
2. `launch::prepared` consumes the harness's complete `PreparedStart`, opens
   NUL stdin, duplicates only the three stream handles for inheritance and
   supplies an explicit handle list, Unicode environment and optional desktop
   to `CreateProcessW`. The normal mode uses `CREATE_NO_WINDOW`. It creates no
   job; only the [writer of the clock cases](#clock-record) is born in one that
   the kit made. The resulting process handle goes through `Process::from_started`.
   A separate duplicate has only `PROCESS_QUERY_LIMITED_INFORMATION` for
   `K32GetProcessMemoryInfo` and cannot end a process. The inner launcher also
   accepts pipe streams for the future page driver.
3. `EnumDesktopWindows` collects windows on both desktops. An enumeration with
   no callbacks, return zero and error zero or six is recorded as empty, not
   a call failure. Empty evidence still cannot pass the shell-window count.
4. Job members must own no `ConsoleWindowClass`, `PseudoConsoleWindow` or
   `CASCADIA_HOSTING_WINDOW_CLASS` window on either desktop, and no member can
   be `OpenConsole.exe`. No member has a visible window on the caller desktop.
   Exactly the requested number of visible shell windows titled `UtaiEditor`
   must be on the hidden desktop. Windows outside the job are not judged.

These rules exercise the windowless guardian start and ADR-0015's shell
boundary. Pure controls isolate each rule. A real diagnostic launcher test
checks quoted paths, Unicode environment values, stream capture, restricted
memory querying and held-handle shutdown without a desktop name.

The `machine` tests separately attempt an empty hidden desktop, a windowless
child, a deliberately minimized console and the stacked case's placement: a
test thread creates two plain windows on a hidden desktop, the covering one
first, so that it starts below the other; the placement must raise it and lay
it exactly on the other's rectangle, and the swapped check and a check after
the windows have ended must not hold. The same test lays the windows apart as
the clock cases do. `visible_console_handoff_is_found`
is ignored by default and must be started explicitly by hand: it can open
a terminal briefly on the visible desktop on Windows 11. It proves that the
child's pseudo-console window is still found even when a terminal outside the
job owns the visible terminal UI. Denied desktop calls remain failures.

## Page-link evidence

1. `page_links::read` adapts shell `window.closed` and `page.replaced` lines
   into the harness's `CountedEnd` data. Every page end is judged separately.
   Required methods belong to each `ExpectedEnd`; a good last page cannot hide
   a bad replaced page. Null stats are a finding when a page was expected.
   Counters absent from these events remain null and explicitly not reported.
2. The caller names every expected page end. Window id, engine number and page
   ordinal form a deterministic numeric peer identity for the verdict. The
   ordinal distinguishes multiple reloads in one engine. Indices are bounded
   to 1..1023; overflow is an error, never an alias. Process-peer collisions
   are rejected. Missing and extra ends are findings.
3. The kit adds a shell-page rule to the existing table, derived from
   `shell/tauri/src/hop.rs`, `relay.rs` and the slice page. Page senders are
   `shell.qpcSync`, `shell.openWindow`, `transport.command`, `export.start`,
   `settings.get`, `doc.getSnapshot` and `task.list`. The page sends `doc.recover`
   only for a button that no drill presses, so it has no entry, and neither has
   `engine.startAgain`, which it sends only where audio stays off: the bytes of those
   runs are not judged. Core sends
   `transport.stateChanged`, `task.updated`, `engine.status` and `doc.changed`, and
   the shell itself `shell.coreLink`.
   Pages send no `session.hello`. Ceilings are
   188 and 236 for `shell.qpcSync` and `shell.openWindow`, from measured messages, 234 for
   the state notice, whose largest one had 133 bytes on the link of core to audio
   ([harness.md](harness.md)), and 1024 for `shell.coreLink`, room for its coded
   error. `settings.get` and `doc.getSnapshot`, which a page sends at its start,
   `task.list`, which it sends after each new link to core, and `transport.command` and
   `export.start`, which core may
   refuse with a coded error, have the ceilings of the core-shell table,
   `doc.getSnapshot` and `export.start` plus JSON path text; the measured 334 of
   `export.start` is below them.
   The other entries reuse
   same-method test-link ceilings. All page entries remain unmeasured with a real project. The
   existing provisional core-shell table is preserved.
4. Runs controlled through a page require test-client hello, project creation,
   transport notices and task notices; core-shell requires hello, transport
   commands/notices, export start and task notices. Shell-page requires the
   same without hello and with clock sync. Every page that a case expects needs
   `shell.coreLink` too, also a reloaded one or that of a later window: the shell
   tells each page of the link with its first message. Guardian and core-audio keep the
   harness's requirements (ADR-0003), but the guardian needs no `diag.kill` from
   the test: the goodbye of the shell ends the run. The final check of an
   application run also expects the guardian's end of its link to the shell:
   hello, heartbeats, the pin check, readiness and the goodbye.
5. A successful leaking control must yield exactly one `LINK_CEILING` for
   `transport.stateChanged` at core's audio, test and shell ends, shell's core
   end, and shell's page end. Budgets on those links may also fail. Missing,
   repeated or unrelated findings fail the control, as does an ordinary build.

The adapter returns measured-size rows from `verdict::judge` for `result.json`.
Both shell-link tables still need settling from real-project measurements.
Pure controls cover missing/extra/null ends, forbidden and missing methods,
one byte above a ceiling, replaced pages, many small messages and each missing
control end. The combined made-up control yields exactly five findings.

## Page driver

`driver/page-driver.ps1` supports Windows PowerShell 5.1 and lazily loads
`UIAutomationClient` and `UIAutomationTypes`. It reads and writes one JSON
object per line through raw streams using UTF-8 without a BOM. A malformed
line gets an answer and does not end the loop. Every command has `id`,
`command` and `limitMs` (1..240000); answers repeat the id. Success has `ok`
true and `data`; failure has `ok` false, `code`, `step` and numeric `hresult`.

| Command | Other fields | Result or action |
| --- | --- | --- |
| `ping` | `text` | Same text, without loading UI Automation |
| `windows` | `pid`, `title`, `count`, `without` | Wait for exactly that many visible top-level handles after exclusions |
| `read` | `pid`, `window`, `idOfControl` | Join names of descendant Text elements in order; wait while none exist |
| `press` | `pid`, `window`, `idOfControl` | Wait for an enabled control, then the default action of its LegacyIAccessiblePattern |
| `set` | `pid`, `window`, `idOfControl`, `text` | ValuePattern followed by exact read-back |
| `close` | `pid`, `window` | WindowPattern.Close |
| `quit` | none | Answer and exit zero; stdin EOF also exits zero |

Handles are decimal strings. `idOfControl` distinguishes the automation id
from the command id. Reading the control's own Name would read its label,
so the driver always reads Text descendants. It never sends pointer or
keyboard input, takes focus, scans processes or ends one.

A press does not use InvokePattern: on the hidden desktop its Invoke took
2.01 to 2.03 s with both shells, whatever the time limits of UI Automation
and its automatic focus were, and the page got the click only at its end.
The default action of the same button took less than 2 ms, and the page had
the click within 1 ms of it. The .NET client of UI Automation does not have
this pattern, so the script declares the few COM interfaces that it needs and
lets `Add-Type` compile them, which takes a few hundred milliseconds at the
first command that uses UI Automation.

The program writes its embedded script into each run folder, locates
PowerShell through `GetSystemDirectoryW` and starts it with an explicit pipe
list, filtered environment and optional hidden desktop. Commands and answers
have program-side QPC stamps in `driver.transcript.jsonl`. A press requires at
least ten seconds. An answer absent for its limit plus ten seconds is a lost
driver error. Return time from a press is never an acoustic timestamp. Callers
wait for the application notice or log that a press must cause, and refresh
window handles after engine recreation, excluding former handles.

Pure reading parsers cover window/kind/parameters, pending/measured/failed
clock sync, transport/frame, export progress and failure code/text. Unknown
text is an error. Protocol tests initially ran under `machine`; ping, bad
JSON recovery, unknown command, missing field, escaped Unicode round trip,
missing-window press, quit and EOF all passed in the sandbox, so those tests
now run under `programs`. Real control invocation on a hidden application
window still requires a machine with WebView2 or shell B.

## Fixture page

`pages/gates/` is the test fixture of the shell gates, a page that does on purpose what no page of the product may do
([ui-audio-lint.md](ui-audio-lint.md#the-test-fixture-of-the-shell-gates)). `run_ui.py` builds it into `WORK/gates-page`,
and `app_root.py --ui WORK/gates-page` puts it in the place of the UI's pages. `check_test_fixture.py` keeps it out of
the product. It has three parts:

- The control of the gate for input methods: the lyric test page of the UI ([shell.md](shell.md#running-it)) with another
  key handler, which commits on every key down of the Enter key, so on the one that confirms a composition too.
- A tone: the button `tone-on` plays 440 Hz at a gain of 0.01 for two seconds. The output `tone-state` shows the state of
  the page's audio context, and `tone-peak` the highest sample since the press on the way to the page's output, 0.0100
  for a whole tone. Both are needed: a context is `running` without any sound too. The context stays open after the tone
  until `tone-off` closes it; without one the outputs show `none` and 0.0000.
- A picture: a canvas over the whole window with the dark colours of the theme, drawn anew on every frame. The button
  `picture-normal` shows it, `picture-black` and `picture-frozen` make it black or let it stand still, and the output
  `picture-state` names what was last drawn (`none` before the first press). `picture-open` opens another window, which
  shows the normal picture at once. The canvas covers the buttons, and UI Automation presses them all the same.

## Application runs

```sh
slice-e2e run --app-root ROOT --leak-audio FILE [--shell tauri|electron] [--only plain|tapped|control] [--output default|null]
```

Build diagnostic guardian, core and audio into PROGRAMS and the slice page
with `run_ui.py`. For shell A, build the ordinary Tauri shell into PROGRAMS
and use the unpacked WebView2 runtime. For shell B, use the folder ASSEMBLED
from [the Electron package](shell-electron.md). Choose one command per ROOT.

```sh
python tools/dev/app_root.py --shell tauri --out ROOT --programs PROGRAMS --runtime RUNTIME --ui WORK/slice-page
python tools/dev/app_root.py --shell electron --out ROOT --programs PROGRAMS --runtime ASSEMBLED --ui WORK/slice-page
```

FILE is a separate debug `audio.exe` built with `diag,leak-samples`. Release
intentionally refuses that feature. The control copies FILE into its new media
folder so its image remains below ROOT for the independent scan.

For both `run` and `engine`, `--shell` selects the shell description. The
default is `tauri`. The kit reads the shell entry in `app/<version>/plan.json`
and checks the program, arguments and stdout mode against that description.
For `electron` the kit's plan, like the assembled one, gives the shell the
data folder alone: shell B turns on the pages' accessibility tree itself,
before its first window, so UI Automation reaches the page without a switch
of the engine, which would lock a mode that users never have. A root
containing the other shell gives exit 3 and names the
`--shell` value to use. A `guardian.failed` before readiness, including
`SHELL_RUNTIME_ACL_FAILED` for the engine folder, fails the start.

On a test machine that does nothing else, the same command also shows what the
shell and its browser engine write outside ROOT ([ci.md](ci.md), "Writes outside
the app root"):

```sh
python tools/ci/check_outside_writes.py --inside ROOT -- slice-e2e run --app-root ROOT --leak-audio FILE --shell tauri
```

It writes two small files and a registry key into the profile and removes them again,
or names what it could not remove. When the kit ends with another code than 0, the
findings count and a pass does not. Exit 2 is never a pass.

Each start has an exclusive media folder and a 240-second deadline. First the journal
that the start before it left is removed, unless no test made it or a core still has
it; then the kit stops with a message ([harness.md](harness.md), "Library and
ownership"). The root must have no live process either. The harness starts core, audio
and shell in order. Shell uses `shell.policies` as its first log event and
`core.connected` as readiness. Each program has 90 seconds until it is ready, which
is longer than the shell's own engine check. The test client creates the default noise project and receives notices;
all Play, Stop and export requests go through page controls. The page's clock
must be measured before commands. Startup order, engine pins, logs, streams,
unexpected link/page losses and any UI sound event are judged independently.

In the shell tree, shell A counts every `msedgewebview2.exe` as an engine
process. Shell B counts every `utai-ui.exe` except the shell itself, identified
by pid and creation time. `ENGINE_IMAGES` requires at least one such process
and checks every image against the bundled runtime folder. For shell B,
`SHELL_PIN_FOLDERS` also checks the engine name, matching versions, both
reported data folders against the plan and the crash folder below them, and
`SHELL_ACCESSIBILITY` (`app_judge::accessibility`) requires the shell's first
`shell.accessibility` line before its first `window.opened`, with
`nativeAPIs` and `webContents` among its `features`. A missing line, a start
that opened no window, a line after the first window or a missing feature is
a finding; the detail names the features that were read. Every case on shell
B asks it beside the pins, through the one function `app_judge::engine_checks`:
the application runs, the engine cases, the crash case, the held cases and
each stacked round.

The plain start records loopback before guardian starts, samples job/guardian
private bytes five seconds after readiness and loading before reading the page,
opens two more windows, compares both process lists with job membership and
checks both desktop window lists. It warms up the device with a first Play,
waits two seconds after Stop, then judges another Play lasting at least three
seconds and waits 1.5 seconds after Stop. Four memory samples are recorded and
not judged. It retains old and new member handles, requires at least two engine
processes still alive, ends guardian through its handle and waits for all held
identities plus the independent scan and shell windows. Forced ends have no
link verdict because those processes cannot write final counts.

The tapped start plays until at least three seconds of tap frames exist,
stops, exports through the page to a watched new folder, checks task progress
and the page's completion/failure readings, then closes main through UIA.
Shell must exit zero, and its goodbye ends core, audio and guardian, which must
all exit zero too ([guardian.md](guardian.md), "The end of the program"). The
harness ends nothing; it holds core and audio since before the close.
Earlier engine handles are sampled until they end or their wait expires.
The tap is one part from source frame zero with at least 96000 frames; tap and
whole-project export must match source bits and each other where they overlap.
The watch, process logs, both core-shell ends and every expected page end are
also judged. Control repeats this using the leaking audio and requires exactly
the five specified ceiling findings, with optional budgets on those links.

Exit codes are 0 for all pass, 1 for findings, 3 when a run cannot begin, and 4
for no finding but missing evidence. Null output always leaves sound unjudged;
it is never selected automatically. Default-output recorder setup failure names
`--output null`. A failed step after startup is a finding and triggers
held-handle cleanup. Panics within application steps are caught for the same
cleanup path. A nonempty final root scan prevents another start.

Stdout contains check codes, results and numbers, then findings, and media
folder names relative to ROOT. `result.json` keeps checks, findings, explicit
not-asked checks, step seconds, measured message sizes, memory, pin versions,
sync round trip, QPC moments and survivors. It records `shell`; the features
that shell B turned on stand in the detail of `SHELL_ACCESSIBILITY`. Shell B
has no diagnostic build and answers
`shell.qpcSync` itself, so `roundTripUs` measures the release shell's round trip.
Packet/WAV files, raw logs, process
and window lists, watch events, engine-exit observations and the driver
transcript remain locally. Nothing is removed or uploaded. Reports do not copy
device identities or local absolute paths to stdout.

`programs` runs plain and tapped rehearsals with copied real guardian/core/audio,
null output and `test-child idle` as shell. The page interface sends the same
requests through the harness client; the recording interface supplies packets
around real command/notice stamps. Windows are explicitly made-up evidence.
Only the shell description omits its nonexistent log, readiness, engine, pages
and core link, listing each as not asked. Both rehearsals exit 4 with only
sound missing. A counterfactual device-open line passes the same sound data;
a long tail fails. Ignored Stop, wrong export path and a guardian deliberately
left alive are red controls, followed by safe cleanup. A saved rehearsal folder
with exact shell log shapes tests the full shell/page verdict and its controls.

On a real machine the assembled application with shell A ran every shell-A start
and case of this document on a hidden desktop, with real page invocation and
audible playback, and each ended as expected. With shell B it ran the tapped,
control and plain starts with null output, audible plain starts and the browser,
renderer and held cases, and each ended as expected, first while the kit still
gave it the switch that forces the engine's complete accessibility mode and,
except the audible starts, again with the data folder alone, where
`SHELL_ACCESSIBILITY` passed in every case. The held reload ends its
renderers one at a time so that it tests held requests; close-together ends of
stacked windows are tested by `stacked-reload`, which passed three runs with
shell A and eight with shell B and failed every round with shell B's package
from before the switch that avoids the engine's defect (below). `renderer-crash`
passed ten runs with shell A and five with shell B. The 100 ms and one-second
timing candidates, the level factor and the page and core-shell ceilings are
still candidates from that one machine; the tail limit of rule 5 is fixed.

Persisted window evidence includes only job members. It preserves the product
title `UtaiEditor` and replaces other titles with `<other-title>`; unrelated
desktop application content is never copied into the evidence folder. The pure
window judge receives the complete collected list before that filtering.

## Browser loss

```sh
slice-e2e engine --case browser --app-root ROOT [--shell tauri|electron]
```

Both shells use null output and the hidden desktop. For shell A, the kit
selects the WebView2 process below the shell whose command
line has no `--type=` and ends that identity through guardian diagnostics four
times. After each of the first three it waits for `browserProcessExited` with
`recreate`, another successful pin report, the next engine's `window.opened`,
a new visible handle excluding old handles, a page read and measured clock sync.
All four losses must fit the 300-second restart window; the run's overall
deadline is 240 seconds.

The fourth loss must have action `none`, followed by `shell.failed`, then the
shell's `link.stats` for core. Guardian must report shell exit one, and core
must write its shell-peer counts. Audio, the test link and core then end in
order. Four `page.replaced` ends, `main:1` through `main:4`, each require
`shell.qpcSync`; no closed-page end is expected. There is no tap and no byte
budget: `LINK_BUDGET_INPUT` is the expected not-asked budget result; all other
link findings count. Message ceilings still apply.

`NtQueryInformationProcess` class 60 reads the command line through a new
limited-query handle with verified creation time. Only a sanitized `--type=`
value leaves that function, and no command line is written to an artifact.
Failure to collect it means could not judge. The pure case judge checks the
four losses, actions, final stats ordering, exit and core counts. Its controls
remove or move stats, change the exit, remove a loss, allow another recreation,
remove core's line or exceed the restart window. The query call itself passed
against a known creation-time identity in `programs`; the browser drill has
passed on a real machine with both shells.

For shell B the browser process is the shell. The single process without
`--type=` must match the shell pid and creation time from `proc.started`.
The kit calls `diag.kill` once with exit code 1. `ENGINE_MAIN_EXIT` checks
that guardian observed this exit. `ENGINE_MAIN_SILENT` requires one shell
start, no browser loss report and no window with a new engine. There is
no recreation. `ENGINE_HELPERS_ENDED` waits up to ten seconds on the held
helper handles and names survivors by pid and type. A missing handle means
could not judge. `ENGINE_CORE_STATS` requires core's counted end for the shell.
The killed shell cannot report its own link or page ends.

## Renderer and held-page loss

```sh
slice-e2e engine --case renderer --app-root ROOT [--shell tauri|electron]
slice-e2e engine --case held-reload --app-root ROOT [--shell tauri|electron]
slice-e2e engine --case held-close --app-root ROOT [--shell tauri|electron]
```

The renderer and held cases use the same steps on both shells; the pin check
follows the shell (`SHELL_PIN_PATHS` on A, `SHELL_PIN_FOLDERS` and
`SHELL_ACCESSIBILITY` on B) and the engine counts use the shell's engine
image.
Renderer loss ends every collected `--type=renderer` identity below shell with
only main open. It requires `renderProcessExited` with action `reload`, a
replaced old page, the same window handle, a new measured page clock, a Play
notice and playing reading, then main close and exit zero of shell, core, audio
and guardian. The two main page ends have separate required-method sets. Audio
ends in order too, so its end of the link with core must be counted and has the
requirements of core's end. The null-output run has no byte budget and still
checks message ceilings and final link counts.

The held cases plan shell alone, ready at `window.opened`. After startup the kit
starts `stand-in-core.exe --run-id RUN` through its own process handle on the
hidden desktop. The stand-in must be beside the kit executable, outside ROOT;
its two stdout/stderr captures remain in the media folder. `run_drill_kit.py`
builds the stand-in in debug only, so copy that `stand-in-core.exe` beside a
release `slice-e2e`. No test client
connects to its core pipe. After core connects, the page opens w2 and measures
its clock. The first stand-in is ended through its start handle. After
`core.lost`, Play is pressed in w2. The press returns when the control was
invoked, before the page has sent its request, so the kit reads w2's
`in-flight` reading until it shows one request without an answer, then waits
250 ms more, which makes it likely that the request waits in the shell.
Without that reading within two seconds, and once more after the 250 ms, the
kit reads w2's `failure` reading. The shell gives a held request up by itself
only after five seconds, so a failure read within four seconds of writing the
press means the request was answered while core was away (`HELD_ANSWERED`, a
finding); a later failure, or none when the reading never showed one request,
leaves the case `HELD_REQUEST_SENT`, could not judge.
Then w2 is closed, or all current renderer identities are ended one at a time,
newest first. Before each next end the kit waits until the shell has written as
many new loss lines (one per window) as renderers were ended, at most five
seconds, and then one second more. They end one at a time so that held-reload
tests held requests; close-together ends of stacked windows are tested by
`stacked-reload` (below). Without the lines it goes on, and the
old page's end is judged as below. The old page
must write `page.heldDropped` for `w2:1` with count one. Reload also requires
its replaced-page end and reload actions. The old page's end (`page.replaced`
or `window.closed`) must count the request among the `transport.command`
messages it received; if it counts none, the request had not reached the
shell, the case is `HELD_REQUEST_SENT`, could not judge, and the final link
verdict is not asked.

A second owned stand-in reconnects, main's clock is measured, and Play on main
must produce its playing reading. Closing main ends shell and guardian zero.
The second shell-core connection must count one outbound transport command and
one inbound answer: the request from the gone page was never sent. Both
stand-ins are ended through their own handles even on failure.

`HELD_TIME` starts when the kit writes the press and ends when it receives
the old page's independent end log. QPC conversion gives a conservative upper
bound. Above four seconds
or without evidence the case cannot be judged; no driver return time supplies
the end. The result names this timing basis. Outside that interval final link
expectations are explicitly not asked, since the request could have expired
under shell's five-second hold limit.

The stand-in writes no product core counted end. Its two shell-reported ends
therefore use an explicit `shell<->stand-in-core` adapter pair with the existing
core-shell method ceilings. Product core-shell still requires core's own end;
that harness rule is unchanged. Page ends and the guardian-test link retain
their normal roles. The absent budget is not asked. Pure controls change the
reload action, remove a replaced/closed page, change the drop count, add a new
connection command or exceed the four-second interval. The real renderer and
held cases need a machine that permits the hidden desktop and real shell
windows, and do not run in CI; they ran on a real machine with both shells
(see Application runs).

## Renderer crash

```sh
slice-e2e engine --case renderer-crash --app-root ROOT [--shell tauri|electron]
```

The other cases end a renderer; this one crashes it, so that the engine's own
crash handler has to work inside the application's job. The case starts core,
audio with null output and the shell, opens w2 and then w3, each only when the
clock of the window before is measured, and reads all three windows. It takes
the newest `--type=renderer` process below the shell, which must be in the job,
and starts a thread in it that reads an address without memory. Then it waits
at most fifteen seconds for the shell's loss line and the engine's finished dump,
reads the windows and their handles again, presses Play in the window that was
hit and reads `transport` in every window that answered. After the process
lists and the job's members it ends guardian through its handle and judges the
end as the plain start does.

Nothing outside the shell says which renderer serves which window, so the
shell's loss lines decide which window was hit. One fault can give several
findings. Read them in this order; the first one names the cause:

| Code | What it says |
| --- | --- |
| `PROCESS_*`, survivors, `PROCESS_END_*` | every process is in the job and none outlives guardian |
| `CRASH_TARGET` | a popped-out window was hit; otherwise the run could not be judged |
| `CRASH_DUMP` | the engine's handler wrote the dump of this crash into the folder that the shell reported |
| `CRASH_BACK` | the window that was hit shows a new page, and the shell ended the old one |
| `ENGINE_WINDOW_HANDLE` | the windows kept their handles, and the one that was hit its id, kind and parameters |
| `CRASH_OTHERS` | each other window still shows its page from before |
| `ENGINE_PAGE_PLAYING` | each window hears from core after the crash |
| `PAGE_END_COUNT`, `SHELL_LINK_LOSS` | the log tells of no other lost or replaced page |

The dump of this crash is a new one below `ROOT/webview` that names the
renderer's pid and, as the crashed thread, the thread that the kit started. A
renderer that was only ended leaves none. Shell A reports the folder of the
dumps, shell B the folder of the crash database, where they lie in `reports`
(`application::Engine::dumps`). A step that was not reached gives could not
judge, never a pass. If the case crashed nothing or hit no window,
`CRASH_TARGET` says so, and the checks that build on it are left out.

In `result.json`, `renderers` holds the number of renderers before the crash,
the number of windows and the windows that lost their page together, so it shows
whether the renderer that crashed served more than one window. It does not show
whether the others share one: three renderers can also be one that serves two
windows and a spare one. A window that loses its page with another one is a
finding of `CRASH_OTHERS`. `losses` keeps the reason and the exit code of each
loss line, `dumps` the name, size, place, pid, thread and exception code of each
new dump. The kit never copies a dump. The limit flags of the job are not asked,
because the kit holds no handle of the application's job.

This case alone opens a process with rights that can change it: `crash::crash`
asks for the rights that starting a thread needs, for the renderer that its pid
and creation time name (see `check_process_end.py` in [ci.md](ci.md)).

Afterwards the app root holds a dump with memory of the renderer. Delete the
root; do not copy or pack it. Whether a size limit and a retention period will
cover such dumps is open in ADR-0013. The case needs a machine that permits the
hidden desktop and real shell windows and does not run in CI. It may run on a
development machine: a renderer of either engine that was crashed in this way
left no report and no event of Windows.

## Audio that ends

```sh
slice-e2e engine --case audio-playing --app-root ROOT [--shell tauri|electron]
slice-e2e engine --case audio-exporting --app-root ROOT [--shell tauri|electron]
slice-e2e engine --case audio-off --app-root ROOT [--shell tauri|electron]
slice-e2e engine --case audio-loads --app-root ROOT [--shell tauri|electron]
```

ROOT is that of [an ordinary run](#application-runs), with the slice page. Here and in the cases of
[a shell that ends](#shell-that-ends-or-is-closed) audio has the `restart` of the plan in ROOT; in the others it never
starts again. The windows are on the hidden desktop and audio has null output, so nobody sees or hears anything. The kit
ends audio through `diag.kill` with the code 1, as "End task" of the Task Manager does, and uses only what a user has:
the buttons and the readings of the page. What it asks core itself is the list of the tasks, and a new track to see
whether the document can still be changed.

`audio-playing` and `audio-exporting` have a project of three minutes and end audio once, after a second of sound or
when the export has begun. In all four cases:

| Code | What it says |
| --- | --- |
| `AUDIO_STARTS` | core and the shell started once, and audio as often as the case expects |
| `AUDIO_ONE_AT_A_TIME` | the guardian logged the end of each audio process before the start of the next one, so no two can sound at the same time |
| `AUDIO_SAME_PAGE` | the page is the one from before the first end: it still shows the clock mapping that it measured at its start, and the shell logged neither `page.replaced` nor `shell.rendererGone` |

`audio-playing` and `audio-exporting` go on when the page says that audio is back, the first one after two seconds in
which it only watches:

| Code | What it says |
| --- | --- |
| `AUDIO_TOLD` | the page heard `restarting` and then `running`, and nothing else after the end. `heardMs` and `drawnMs` in `result.json` are the milliseconds from `proc.ended` in the log of the guardian until the page heard and drew each state; they are recorded and not judged. The page hears of the end from core, which can be some milliseconds faster than the guardian |
| `AUDIO_PLACE` | playing: the transport is `paused` at a frame above 0, and at most one block (512 frames) above the last one that the ended process had recorded (`--tap`), so nothing is skipped. The header of that file is not finished, so its length counts |
| `AUDIO_QUIET` | playing: the next process recorded nothing, and the transport stayed where it was, until the kit pressed Play |
| `AUDIO_PLAYS_ON` | playing: after that Play the recording is the project from that frame on, at least a second of it, until Stop |
| `AUDIO_EXPORT_TOLD` | exporting: the task of the export has failed with `EXPORT_INTERRUPTED`, and its diagnosis names the process that ended |
| `AUDIO_EXPORT_SHOWN` | exporting: the page shows that error as its last failure |
| `AUDIO_EXPORT_LEFT` | exporting: neither a file of the export nor a partial one was left |
| `AUDIO_EXPORTS_AGAIN` | exporting: the next export, to the same path, is the whole project |

`audio-off` ends each audio process as soon as the page says that it is back, until the guardian starts it no more. Then
it presses "Start the sound again" and Play, and ends that audio process too.
`audio-loads` replaces the project by one whose sound the kit holds open without sharing it. Audio waits a second for
such a file ([audio.md](audio.md)), and the kit ends it in that time, twice in a row, so core keeps the project back
([core.md](core.md#while-audio-is-away)). Then the kit lets the file go and presses "Start the sound again". If audio
answered to such a load before its end, the case could not judge.

| Code | What it says |
| --- | --- |
| `AUDIO_REASON` | the page shows `down` with `PROC_RESTART_BUDGET_SPENT`, or `running` with `AUDIO_LOAD_ENDED` |
| `AUDIO_REFUSED` | a Play fails with the same error |
| `AUDIO_EDITS` | core records a change of the document |
| `AUDIO_KEPT_BACK` | loads: no process of audio loaded that project before the button |
| `AUDIO_STARTS_AGAIN` | off: the guardian was asked once, after four starts, and started audio once for it, and the page then showed that it plays. loads: audio loaded the project, the page shows `running` without an error, and the guardian was not asked |

`AUDIO_STARTS` expects five starts in `audio-off`, the last one for the button, and three in `audio-loads`. In
`audio-off` the kit waits 8 s each time after the page has said that audio stays off, longer than any wait before a start
that comes by itself.

Every case also has the checks of the engine's versions, the unexpected events and the containment by the job. The lines
of the guardian that say that audio ended are left out before the unexpected events are judged, because the kit ended
it. Each run has a guardian of its own, so one can follow the other at once and still has all restarts. The cases need a
machine that permits the hidden desktop and real shell windows and do not run in CI.

## Shell that ends or is closed

```sh
slice-e2e engine --case shell-playing --app-root ROOT [--shell tauri|electron]
slice-e2e engine --case shell-exporting --app-root ROOT [--shell tauri|electron]
slice-e2e engine --case shell-off --app-root ROOT [--shell tauri|electron]
slice-e2e engine --case core-off --app-root ROOT [--shell tauri|electron]
slice-e2e engine --case close-playing --app-root ROOT [--shell tauri|electron]
slice-e2e engine --case close-exporting --app-root ROOT [--shell tauri|electron]
```

ROOT is that of [an ordinary run](#application-runs), with the slice page. In the other cases the shell has
`connects: false` in the kit's plan and never starts again. Here it has `connects`, `readyTimeoutMs` and `restart` of the
plan in ROOT, audio has its `restart` too, and the guardian starts without standard streams, as from a shortcut, because
only then does it show [the report window](report-window.md). All windows are on the hidden desktop, and audio has null
output. The project is three minutes of noise, but short in `shell-off` and `core-off`.

The kit ends the shell, and core in `core-off`, through `diag.kill` with the code 1, as "End task" of the Task Manager does.

`shell-playing` and `shell-exporting` open a second window, move both, wait until the shell must have told the guardian
of their places, and start the sound or an export. Then the shell ends once. When the windows are back, the kit ends a
renderer of the new shell too. `test-child clockWriter` takes the place of the clock pipe of audio, as in
[the clock cases](#clock-record), and stays the same process throughout. It lies beside `slice-e2e.exe`. A case that needs
a program there looks for it before anything starts; without it the kit names the program and the command that builds it,
and ends with exit 3.

| Code | What it says |
| --- | --- |
| `INTERFACE_STARTS` | core and audio started once and the shell twice, after one `proc.restarting` |
| `INTERFACE_REPORT`, `INTERFACE_REPORT_WENT` | a report window came on the desktop within 15 s of the end, and none was left within 15 s of the next shell's windows. It can come after them, because that shell is often there in half a second |
| `INTERFACE_WINDOWS` | the next shell has the same windows, by the ids that their pages show, each where it was. A pixel is allowed on each side ([shell-electron.md](shell-electron.md)) |
| `INTERFACE_KEYBOARD` | the first main window was the active one of its thread, and no window was once they had come back. The guardian let one start of the shell to the front (`shell.toTheFront`). Which program is in front cannot be seen on a hidden desktop |
| `INTERFACE_CLOCK` | both processes of the shell logged `clock.connected`, so the clock record reached each |
| `INTERFACE_STREAM` | playing: audio opened its output once |
| `INTERFACE_SOUND` | playing: the recording of the engine (`--tap`) grew as the clock did from before the end until the windows were back, by 500 ms less at most |
| `INTERFACE_RECORDING` | playing: Stop in the new main window ended the sound, and the recording is the project from its first frame on, without a gap |
| `INTERFACE_EXPORT` | exporting: the exported file is the whole project. If the export ended before the shell, the case could not judge |
| `INTERFACE_RENDERER` | the guardian logged the end of the renderer (`session.reported`), and no report window came for it |

`shell-off` ends every shell as soon as its window is there, until the guardian starts it no more, presses "Try again" in
the report window, does the same once more and presses "Exit". These are buttons of Windows, in which the page driver
finds no action, so the kit posts the click to them (`desktop::click`).

| Code | What it says |
| --- | --- |
| `OFF_STARTS` | four starts before each press, also 8 s after the fourth end |
| `OFF_SHOWN` | the report process logged the state `keeps-closing` twice |
| `OFF_PRESSED`, `OFF_AGAIN` | it logged both presses, and after "Try again" the window came and the report went |
| `OFF_EXIT` | the guardian ended with 0 within 40 s of "Exit" |

`core-off` ends core, which the guardian never starts again, presses Play, and then ends the shell. Only the guardian
knows that core stays off, and each shell has to pass it on to its pages ([protocol.md](protocol.md), "Relays").

| Code | What it says |
| --- | --- |
| `CORE_OFF_STARTS` | core and audio started once and the shell twice |
| `CORE_OFF_TOLD` | the page showed the link to core as `away` with `PROC_STAYS_OFF` within 60 s |
| `CORE_OFF_REFUSED` | Play failed with the same error |
| `CORE_OFF_NEXT` | the page of the next shell, which never had that link, showed the same |

`close-playing` and `close-exporting` close the main window as its X does.

| Code | What it says |
| --- | --- |
| `CLOSE_ENDED` | the guardian ended with 0 within 40 s, and the shell did not start again. That is time for all [limits of the end](guardian.md) one after the other; `exitMs` in `result.json` is what it took |
| `CLOSE_GOODBYE` | the log of the shell has `core.closed` before `window.closed`. The shell ends its link to core right before it says goodbye, so the goodbye does not wait for the window, which a web engine that stands still does not let go |
| `CLOSE_FILE` | exporting: no file has the name of the export. If the whole project is there, the export was faster than the press and the case could not judge |

Every case also has the checks of the engine's versions, the unexpected events, the logs and the containment by the job.
The lines that say that the shell or the renderer ended, or in `core-off` that the link to core broke, are left out before
the unexpected events are judged, because the kit caused them. The cases need a machine that permits the hidden desktop
and real shell windows and do not run in CI.

## Tone in a muted window

```sh
slice-e2e engine --case silence --app-root ROOT [--shell tauri|electron]
```

ROOT holds the build of the [fixture page](#fixture-page) in the place of the UI's pages; the case refuses any other
page. It is the control of gate 11 of ADR-0015: that gate waits for the engine's report of a page that plays sound,
which is worth something only if the engine gives the report under the mute at all.

The case starts core, audio with null output and the shell on the hidden desktop, and makes the default noise project,
so that the next start may remove the journal ([harness.md](harness.md), "Library and ownership"). Both shells mute a
window before they load its page, then ask the engine whether it is muted, and log the answer as `muted` in
`window.opened`. The case waits for that line of main and presses `tone-on` only if `muted` is true. The line does not
say that the mute holds, so the case also watches the audio sessions of the shell. An active one means that a person may
hear the tone, and the case then ends the application at once, because a press of `tone-off` would need a page that
still answers. Without an active session the case waits at most ten seconds for the page to say that it plays and two
more for the report.

| Code | What it says |
| --- | --- |
| `SILENCE_TONE` | `tone-state` said `running` and `tone-peak` was above 0; otherwise the case could not judge, because a tone that the page never played says nothing about the engine's report |
| `SILENCE_REPORT` | the shell's log has a new `shell.uiAudioEmitted`; without one the case has a finding |
| `SILENCE_MUTE` | no look found an active audio session of the shell; one is a finding. Without a look, or when at least half of them failed, the case could not judge |

From before the press to the end of the tone the case looks again and again at the audio sessions of all playback
devices, with a pause of 50 ms between two looks (`sessions::Watch`). An owner counts if it is the shell or was started
below it. A look fails when Windows does not answer, as while a device goes away, or when a start time that was not read
hides whether an owner belongs to the shell; the next look asks again. An owner that ended before the list of the
processes was read is counted as unknown. `sessions` in `result.json` holds these numbers and, for each owner that
counts, its pid, its creation time and whether a session of it was active. Nothing is kept of other programs or of the
devices. A session of the shell that was never active is recorded and not judged. No run with either shell has shown a
session of the shell so far.

A `machine` test compares the watch with a second reading of the sessions, for every program that has one at the moment.
What it does not show is a real session that begins after the first look, or one that several processes share, for which
Windows names only the process that made it.

The report of the case's own tone is an error line in the shell's log. The case leaves it out before it judges the
unexpected events; a report before the press or of another window stays a finding. Links and the containment by the job
are not asked here. The case needs a machine that permits the hidden desktop and real shell windows and does not run in
CI.

### Without the mute

```sh
slice-e2e engine --case silence --unmuted --i-was-told-to YYYY-MM-DD --app-root ROOT [--shell tauri|electron]
```

This is the control of the case itself: the same press of the same button with a shell that does not mute its windows.
Only there can it be seen that a tone that gets out would be noticed. Whoever is near the machine can hear it for two
seconds, although the window is on the hidden desktop, so the command asks for the day of the leave, as
[the checks on the shown desktop](#checks-on-the-shown-desktop) do. Only the command with that day takes such a shell:
every other command of the kit refuses its ROOT. A shell that mutes its windows is refused in turn.

`SILENCE_TONE` is judged as above. Each of the others is a witness that must notice the tone. One that does not is worth
nothing, in the runs of the muted shell too, so it could not judge, which is no finding on the shell:

| Code | What it says |
| --- | --- |
| `SILENCE_REPORT` | the shell's log has a new `shell.uiAudioEmitted` |
| `SILENCE_SESSION` | a look found an active audio session of the shell. It does not end the case here |
| `SILENCE_LOOPBACK` | the highest sample that the shell and the processes below it played is above 0.001, on whatever device. If this recording cannot start, the tone is not pressed. It needs Windows 11 or a server from build 20348 on |

Neither shell has a switch for this. Both have to be built for it, and the title of their windows is then
`UtaiEditor (unmuted control)`, by which the scripts know them:

- Shell A gets the feature `unmuted-control`: `cargo build --locked -p utai-shell-tauri --features unmuted-control`. The
  compiler refuses it in a release build, and `check_crate_graph.py` refuses it as a default. The program takes the place
  of the ordinary `utai-ui.exe` in the target folder, so build it into another one, with guardian, core and audio.
- For shell B, `tools/dev/electron_unmuted.py` takes the options of `electron_checks.py`, changes the mute and the title
  in a copy of the bundled scripts, each of which it must find there exactly once, and assembles NEW/electron from them.

```sh
python tools/dev/app_root.py --unmuted-control --shell tauri --out ROOT --programs PROGRAMS --runtime RUNTIME --ui WORK/gates-page
python tools/dev/app_root.py --unmuted-control --shell electron --out ROOT --programs PROGRAMS --runtime NEW/electron --ui WORK/gates-page
```

PROGRAMS holds the diagnostic builds of guardian, core and audio, as for every run of the case, which connects to core as
a client from outside.

Without `--unmuted-control` the script refuses these shells, and with it all others. ROOT must not exist, so that no
such shell lies in a folder where somebody expects another one, and the file `unmuted-control.txt` in the program folder
names it. `check_test_fixture.py --tree` refuses such a root as `FIXTURE_UNMUTED`. Delete ROOT after the run. If the
command was ended from outside, such as with Ctrl-C, the shell still runs on the hidden desktop: end `UtaiEditor.exe` of
ROOT first, which takes the other processes with it.

## Clock record

```sh
slice-e2e engine --case clock-stress --app-root ROOT [--shell tauri|electron]
slice-e2e engine --case clock --app-root ROOT [--shell tauri|electron] [--minutes 2..60] [--channel | --no-diag]
```

Both cases follow the clock record from its pipe to the pages of a shell. ROOT holds the diagnostic builds of the
programs, for shell A also of the shell, and in the place of the UI's pages the
[clock test page](shell.md#the-clock-test-page), `WORK/clock-page` of `run_ui.py`. `test-child.exe` lies beside
`slice-e2e.exe`, outside ROOT. The audio process has null output and does not serve its clock pipe, so the kit starts
`test-child clockWriter` ([guardian.md](guardian.md)) in its place, once the application runs. Such a writer ends only
when somebody ends it. The kit starts it in a job that ends with the kit, however the kit ends (`clock::writer`); no
other process is in that job. Each writer that can have an epoch gets one of its own, so a record tells who wrote it.

An engine gives a hidden page no frames. The kit reads `visibility` and `visibility-changes` with every look, places the
windows 100 px apart, so that none covers another one fully, and ends the steps at the first page that is or was hidden.

Two checks go before all others, because nothing else is worth anything where their answer is no: `CLOCK_VISIBLE`, no
page was hidden at any time, and in the case `clock` `CLOCK_CONTROL`, the control was red. Such a run could not be judged
and ends with exit 4. `result.json` then has this check alone and everything else under `withheld`, and the kit prints
what it would have found as `withheld finding`. Where the steps failed before there was an answer, nothing is withheld:
the check could not be judged, and the failed step is a finding.

### One place, read while it is written

`clock-stress` has one window. The page counts for 30 s at a time (`stress-copy`, `stress-mapped`) against a writer at
full speed: first one that does it right, then two that do not. For shell B the writer gives at most one notice in a
millisecond, because each one becomes a message.

| Code | What it says |
| --- | --- |
| `CLOCK_COPY` | what the shell gives: no accepted record was wrong (`badChecksum`, `badOther`, `misfits`). Shell A: could not judge under 1,000,000 attempts, under 1 % accepted, under 1,000 different records, or if no attempt met the writer (`badSequence` 0). Shell B: a message whose two numbers differ is a finding too, and under 10,000 different records the case could not judge |
| `CLOCK_MAPPED` | shell A: the same for the record that the writer itself keeps in the buffer |
| `CLOCK_CONTROL_MIXED` | the writer `mixed` gives records that do not fit; without one the count says nothing and the case could not judge |
| `CLOCK_CONTROL_EARLY` | shell A: the writer `early` gives wrong checksums and records that do not fit, in its own record; otherwise the case could not judge |
| `CLOCK_MAPPING_REFUSED` | shell A, in the place of the two checks of the writer's own record: Windows refused the mapping, to the shell (`IPC_CONNECTION_FAILED`) or to the writer (its number). That answers whether the mapping works, so it is a pass; `notAsked` has the reason |

Every other error to `map` says nothing about the mapping, and the two checks could not be judged. With
`IPC_METHOD_NOT_FOUND` the shell in ROOT is a build without the diagnostic methods. If only the second mapping, that of
`early`, does not come about, `CLOCK_MAPPED` keeps its verdict and its control could not be judged.

### A playing record

`clock` follows a record for `--minutes`, 10 without the option. About once a second the kit reads the last record of
each page, and at least every ten seconds it presses `read` in each. The steps:

1. The control: the writer `static` for 20 s in two windows, against a course that the kit makes up. In both windows the
   record must stand and the playhead must be wrong. A page that is red in another way, for example because it has no
   record at all, has a fault of its own: `CLOCK_CONTROL` could not be judged then, but the case goes on, so that the
   next writer shows the fault.
2. The writer `paced`. A third window opens while it writes.
3. Shell A lets the writer map the buffer, and the kit looks for 11 s at what the pages show of it. Shell B, and shell A
   with `--no-diag`, must refuse `map` and `channel`.
4. The renderer of the third window ends: in shell A because the page writes into the buffer, which is read-only for it,
   in shell B through the guardian's `diag.kill`.
5. The page of the second window is loaded again, as by `location.reload`.
6. Shell A: the browser process of the engine ends. The same shell opens the three windows on a new engine, and the
   writer maps the new buffer.
7. The writer ends. Two looks, one second apart, must show the same last record; then a new writer begins.
8. The second window closes. In shell A it releases the buffer first.
9. The rest of the time with the two windows that are left.

| Code | What it says |
| --- | --- |
| `CLOCK_ADVANCES` | each page showed new records of each writer of its time. A finding: a look later than 10 s found none of them, two looks at least 2 s apart found the same one and no other in between, a record was older or of another writer, or `steps-back` was not 0. Nothing is said about the time between two looks. `numbers` has the longest one without a look for each page and writer; above 10 s the page could not be judged |
| `CLOCK_PLAYHEAD` | the `counter` of each `read` lies between the kit's own readings of the performance counter before the press and after the answer, give or take half of `roundTripUs`, and the `playhead` is within one frame of the writer's course at that counter. A page without a record is a finding. Only an answer within 100 ms can pass; the kit asks up to five times for one. A page without one could not be judged |
| `CLOCK_KEPT` | every page kept the last record of the writer that had ended, and had read no good one for at least a second (`clock-last-good-age`) |
| `CLOCK_METHODS` | without the diagnostic methods: both answers were `IPC_METHOD_NOT_FOUND` |
| `CLOCK_MAPPED` | shell A: the writer's own record advanced in each page too; could not judge if another error than a refusal of Windows kept the writer from it |
| `CLOCK_MAPPING_REFUSED` | shell A: Windows refused a mapping, with the reason; as in `clock-stress` this is a pass. If it refused both, `CLOCK_MAPPED` is left out |
| `CLOCK_POSTED`, `CLOCK_BUFFER` | shell A: exactly one `clock.posted` for each page, also for one that was loaded again and on the new engine, and no `clock.bufferFailed` |
| `CLOCK_READ_ONLY` | shell A: the write into the buffer ended the renderer within 10 s, with the exit code `0xC0000005` |
| `CLOCK_ENGINE_LOSS` | shell A: the shell was started once, so the program went on without its engine |
| `CLOCK_RELEASE` | shell A: the released buffer has the length 0 |

The first engine of shell A need not be number 1, because the shell counts each try while the engine of the last run
still holds the data folder. The kit takes the number from `window.opened`.

In step 4 the kit ends the newest renderer of shell B, because nothing outside the engine tells which one belongs to a
window. If the engine kept a spare one that is newer, the third window would lose nothing and the step would fail after
10 s.

`--channel` also gives the records to each page over a Tauri channel. It is opened after the first mapping, so the first
engine alone has it, and the third window for a few seconds only. `--no-diag` says that the shell in ROOT is a build
without the `diag` feature; the other programs stay diagnostic builds, because the kit ends processes through the
guardian. The case leaves the losses that it causes out before it judges the unexpected events.

`recorded` in `result.json` holds numbers that no check judges: every `read` with its limits, the number of writers
beside the fields of all `clock.connected`, `clock.lost` and `clock.copied` lines, the types and lengths of the values
that each page got, the windows whose page said that it goes away (after step 5 and at the end), and with `--channel`
the characters of one record in the script that Tauri runs for it. A line more than there are writers is a connection
that was lost while its writer lived. The first `clock.copied` line also counts the record of the control, which carries
a fixed time, so its numbers say nothing.

Links and the containment by the job are not asked. The judges take made-up readings in `tests/clock.rs`, where every
code above fails at least once, except `CLOCK_MAPPING_REFUSED`, which is always a pass. The cases need a machine that
permits the hidden desktop and real shell windows and do not run in CI.

## Stacked reload

```sh
slice-e2e engine --case stacked-reload --app-root ROOT [--shell tauri|electron]
```

The engine can treat a window that another window covers completely as hidden.
On shell B, when the renderers of two stacked windows ended close together, the
window whose loss came first reloaded a page that worked and talked to main, but
UI Automation found only empty panes in it
([shell-electron.md](shell-electron.md)). This case stacks the two windows on
purpose, on either shell, so that both the fix and a regression after an engine
upgrade show. On one machine at a display scale of 100 %, shell B read both
windows after the losses in every round of eight runs with the accessibility
switch and of three runs without it, and shell A passed three runs. Shell B's
package from before
`disable-features=CalculateNativeWinOcclusion` failed every round of four runs:
in each, the window whose loss the shell logged first stayed empty, whichever of
the two it was, and the other one read. Without a wait between the ends the
shell logged the second end's loss first in 8 of 24 rounds.

It has four rounds, each with its own start: (1) main's renderer ends first and
w2's at once after it; (2) w2's first, main's at once; (3) main's first, w2's
50 ms later; (4) w2's first, main's 50 ms later. Each round:

1. Starts as the held cases do: the same preflight, the shell-only plan (for
   shell B with the data folder alone), its own media folder, hidden desktop
   and driver, and `stand-in-core.exe` beside the kit as core. Main's control
   opens w2, and both pages must show a measured clock. The driver lists the
   two windows; each handle's own `window` reading tells main's from w2's.
2. Places w2 exactly over main. Both top-level windows are taken from the
   hidden desktop's window list (`EnumDesktopWindows`, as rule 3 of the window
   evidence): the visible windows of the shell process titled `UtaiEditor`,
   exactly two. The one whose handle equals the driver's main handle (in the
   low 32 bits that window handles use) is main's. A short-lived thread on the
   hidden desktop (rule 1 of the window evidence) calls `SetWindowPos` on w2
   with `HWND_TOP`, main's rectangle and
   `SWP_NOACTIVATE | SWP_NOOWNERZORDER`, reads both rectangles with
   `GetWindowRect` and walks up the z-order from main with
   `GetWindow(GW_HWNDPREV)`. The rectangles must be equal and not empty and w2
   must lie above main. Otherwise, when a call fails (its name and error
   number are recorded), when the two windows cannot be found or told apart,
   when the thread gives no result within five seconds (recorded as 1460) or
   when it ends without one, the round cannot be judged (`STACKED_PLACE`).
   Both rectangles are read by the same thread. The kit makes no DPI call and
   declares no DPI awareness, so at a display scale other than 100 % Windows
   scales the coordinates that the thread reads and sets, and two rectangles
   that read as equal can lie a pixel apart: the placement would then pass
   without an exact cover, and the round would test nothing. Run the case on
   a machine whose display scale is 100 %.
3. Reads both windows as in step 6, but without an earlier clock to differ
   from, for at most ten seconds. A window that does not give `read` leaves the
   round unjudged (`STACKED_BEFORE`).
4. Collects the renderer identities as held-reload does. Exactly two are
   required (`STACKED_RENDERERS`); the older is main's and the newer w2's. The
   placement is checked once more, without moving, immediately before the
   first end (`STACKED_PLACE` again, `before the ends` on stdout). The two
   renderers are then ended through the guardian's `diag.kill` method in the
   round's order, with the round's wait between the two calls. Each end is
   recorded before its call, because a call that returns an error may still
   have ended the renderer, and the time its call returned is added after it.
5. Waits at most ten seconds for one new `shell.rendererGone` line with
   `renderProcessExited` per window, counted against the lines from before the
   ends, and records the logged order (their `windowId`s) and the logged gap
   (between their `t` stamps). After a wait of 50 ms a first line of the other
   window cannot be judged (`STACKED_ORDER`). Without a wait the two ends are
   sent well under a millisecond apart, so the round does not decide which
   renderer is lost first, and either order passes: the defect hit whichever
   window lost its renderer first. A gap of 300 ms or more cannot be judged
   (`STACKED_GAP`): the defect was seen with the shell's two losses 1 to 168 ms
   apart and not at 310 ms or more; the gaps between were not measured. A
   missing line leaves both unjudged.
6. Once both lines are there, or the ten seconds are over, reads each window's
   `sync` and then `window` control through `Driver::request` in passes 100 ms
   apart, for ten seconds. Each read has a command limit of four seconds, and
   the driver adds its answer margin. The time is checked before each
   window's read: a read begun within the ten seconds counts, and a read that
   would begin later is not started. W2, which is not covered, is read first,
   so that a lost driver costs the covered window's result only. Each window
   gets one result. `read`: in one pass `sync` is a measured clock that
   differs from the one the window showed in step 3, and `window` names the
   window itself. Only a page that runs and talks to main writes a measured
   clock, so a static control or a frozen first state (`not measured`) does
   not count. A page loaded after the loss is a new document with a new time
   origin, so its clock prints another offset; the text from step 3 is the
   old page, whose tree might still be read, and does not count either.
   `empty`: the driver kept answering, but the window never gave `read` (a
   `timeout` answer, a control not found, a control without text, the clock
   from step 3, any other value, or no read begun within the ten seconds); the
   last answer is recorded. `noAnswer`: the driver gave no answer within its
   limit and is lost; a window not read after that has no answer either. A
   read is begun only while the round's deadline leaves its command limit and
   the driver's answer margin, so the deadline cannot cut a read short. Any
   other error of a read is no answer of a window: the round's deadline, the
   driver's transcript, or a driver that ended between two commands, so that
   the command could not be written. The reads then stop and the round fails
   with `STEP_FAILED`; the windows that had already given `read` keep their
   result. The others are left out of the round's result and not judged, and
   their answers stay only in the driver's transcript. `STACKED_READ` passes
   only with `read`, and its finding stands whatever the logged order or gap;
   a last answer that is the clock from step 3 is named so in its detail. A
   window that still shows the clock from step 3 while no new loss line names
   it cannot be judged instead: its renderer may not have been lost, and its
   old page may simply still run. Each window's result records the clock from
   step 3 (`syncBefore`) and the clock of its `read` (`readSync`).
7. Closes main through the driver if it still answers; shell and guardian must
   then exit zero within 30 seconds. Otherwise the guardian is ended through its
   handle. After a round that failed or cannot be judged, this end adds no
   finding of its own: not the close's `STEP_FAILED` or `STEP_PANIC`, nor
   `GUARDIAN_STATUS`, `GUARDIAN_END`, `STAND_IN_END` or `DRIVER_END` from the
   forced end (the guardian's status and its end through its handle, the
   stand-in's end and the driver's finish). A close that fails, or a process
   snapshot just before it that fails, is the round's failure, and the forced
   end after it adds no finding either. A driver that was already lost adds no
   `DRIVER_END`, because the step that lost it already reported it.

Of the held cases' checks each round keeps the preflight, the pins (with
`SHELL_ACCESSIBILITY` on shell B), the log audit, the judgement of process
ends (held members and the root scan) and the rule on unexpected events.
From the events, for each window whose renderer the
round tried to end, its first loss line and the `page.replaced` end of its
first page (`main:1`, `w2:1`) are filtered first. Containment is judged by the
held cases and is not asked here. The final link and page verdict is held's,
with the `shell<->stand-in-core` pair (requiring `session.hello`), the
guardian-test link (`session.hello`, `diag.jobMembers`, `diag.kill`) and four
page ends: `main:1` and `w2:1` replaced, `main:2` and `w2:2` closed, each
requiring `shell.qpcSync`, and `main:1` also `shell.openWindow`. It is asked
only when main's close ended the round in order and both loss lines were
logged.

After the judging, an error of a later step is a finding of the round under
the code of its step, next to its judged checks, and the steps that do not
need the failed one still run: `MEMBER_WAIT`, `PROCESS_SCAN`,
`PROCESS_IDENTITY` (the guardian's), `PROCESS_END_JUDGEMENT`, `FINAL_LOGS`,
`LOG_AUDIT`, `LINK_JUDGEMENT`, `DESKTOP_CLOSE` and `RESULT_WRITE`. They are
reported whatever the round's result, because each removes evidence that the
round must keep; only the forced end of step 7 stays quiet. Without the final
logs the events, the pins and the link verdict are not judged; without the
root scan or the guardian's identity the process ends are not. The desktop is
closed before `result.json` is written, so the file holds a failure to close
it. Only a panic after the start that the round's steps did not catch leaves
the round with the evidence of a failed start, as the held cases keep it (one
`STEP_FAILED` and no checks).

A root that is not empty after a round (the final scan, or a scan that
failed) makes the remaining rounds `STACKED_SKIPPED`, could not judge. After
a round that kept only the evidence of a failed start, a full root scan of ten
seconds decides this, not the one snapshot of that evidence. A round that
cannot begin is `COULD_NOT_BEGIN` and skips the remaining rounds as well. The
case fails (exit 1) if any round fails; otherwise a round that could not begin
gives 3, and one that cannot be judged 4. Arguments and a missing stand-in
remain exit 3 before any round, and `--case` is checked before the root is
read.

The case folder `stacked.<run8>` below ROOT holds `case.json`: `shell`, the exit
code and one entry per round with its order, asked wait, media folder, logged
order and gap, both placement checks, the two ends, each window's result, last
answer and clocks before and after the ends (after a read that failed, only
the windows that had given `read`), its checks and its findings. Each round's
media folder holds its own `result.json`. On stdout every check names its
round, order and wait, and every `STACKED_*` check the window that it concerns
(`main,w2` when both, as for `STACKED_GAP`); the placement checked again adds
`before the ends`. Every finding starts with its round. The pure judge's
controls, with made-up logs and driver answers, cover every result and
`STACKED_*` code above, the reads that a window repeats until it gives `read`,
the loss lines that count, the deadline before a read and the form of these
stdout lines.

## Crash matrix

```sh
slice-e2e crash --programs DIR --out DIR [--cells NAME,...] [--rounds N]
```

The matrix lets processes of ours end in every way that a test can produce, and
judges what is left ([crash-capture.md](crash-capture.md)). It needs no desktop
of its own, no shell and no sound device. DIR of `--programs` is the folder of a
build with the diagnostic guardian, core and audio engine and `test-child` and
`test-missing-dll` of `workers/test-child`; the programs may be moved to another machine together with
`slice-e2e.exe`. DIR of `--out` must exist and have at most 70 bytes, like the
parent of the harness's run folders. Without `--cells` every cell runs, in
the order of `src/matrix/cells.rs`.

A cell has a guardian and an app root of its own and mostly one planned child, a
fresh copy of test-child. The table in `cells.rs` alone says how it must end. Its
codes are the ones that Windows gives without the client, because the client
leaves each crash to Windows (ADR-0027).

| Cells | What they show |
| --- | --- |
| `accessViolation`, `stackOverflow`, `stackOverflowThread`, `heapCorruption`, `abort`, `purecall`, `invalidParameter`, `cppRaised`, `cppRethrown`, `cppTyped`, `panic` | one dump with its record; the end is a `nativeCrash`, that of `panic` with 101 (`RUST_PANIC_EXIT`) |
| `fastFail`, `rustAbort` | no code of the process runs any more, so there is no dump, and the record says `notRequested` |
| `missingDll` | Windows cannot start the program; the record says `notStarted` |
| `requestDumps` | a process that lives on gets each of its three dumps |
| `noClient` | an access violation without the client leaves no dump, so the dumps of the other cells come from it |
| `exitOne`, `endDefault`, `endOwnCode` | exit code 1 and `diag.kill` with its default code and with 0xE0000001 are no crashes but `errorExit`, and leave nothing |
| `guardianAccessViolation`, `guardianFastFail`, `guardianEnded` | the guardian crashes (`diag.inject`) after it has written a dump, or is ended through its handle while it writes dumps; its job ends a second child that does not notice this by itself; another start in the same root puts the crash folder in order, says so in its log and works |
| `longRoot` | in a root that is too long for the socket the app still runs, and the record of a crash says `noChannel` |
| `product` | core and the audio engine with null output start, are ready and are ended by the guardian with the default code of `diag.kill` (`errorExit`); each logs how it is prepared for a crash |
| `coreEnded` | as in `product`, once core has its link to audio, the guardian ends core with code 1, as "End task" does (`errorExit`). It is not started again (`restart: never`, the plan of the product). Audio lives on until it is ended, and notices that its link to core has ended |
| `audioEnded` | the same for audio under `restart: onFailure`, the plan of the product, and the guardian ends each process of it as soon as it is ready. It starts it again three times and not a fourth time. Core lives on until it is ended, and hears each end, each restart and that audio stays off (`PROC_RESTART_BUDGET_SPENT`) |
| `audioRestarted` | the same for one process of audio, after core has made a project: core hears the end, the restart and the next start, and the next process of audio loads the project from core. Then the kit ends the guardian through its handle, because audio would be started again after each end |
| `shellEnded` | a test-child in the role of the shell says that its window is there, under `restart: onFailure`, the plan of the product, and the guardian ends each process of it with code 1 as soon as it has said so. It starts it again three times and not a fourth time |
| `hang` | a test-child connects and stops its heartbeats under `restart: onFailure` with the shortest limit, 3 seconds. The guardian writes a dump of it from outside (`hangWatchdog`), ends it with 0x20550010 (`hang`) when the dump is over, and starts it again; the next process ends in order, since the kit adds `done` to the commands after the first end |

Each start of a guardian is judged by these checks:

| Code | What it says |
| --- | --- |
| `CELL_ENDED` | nothing ended before it was made to; each child ended within ten seconds after its trigger line (after its start if it writes none, after the request if the guardian ended it; the child of `hang` within 19 seconds after its start), the guardian within ten seconds after its last child, and at most five seconds later nothing below the root runs any more |
| `CELL_WINDOW` | no new visible window belongs to one of these processes, to WerFault, WerFaultSecure or csrss, which shows the error boxes of Windows |
| `CELL_EXIT` | the exit codes of the children in `proc.ended` and that of the guardian from its handle |
| `CELL_TRIGGER` | the child said that it is about to do what the cell is for, and not something else that ends with the same code; not in cells whose child says nothing |
| `CELL_CLASS` | the name of the code and the class of the end in `proc.ended` |
| `CELL_DUMP` | the number of dumps; each names the pid, the thread of the trigger line and the exception code, every part that it lists lies in the file, and it has the registers and the stack of that thread; no other file lies in the crash folder |
| `CELL_RECORD` | each dump, or the reason for no dump, has one record, which agrees with `proc.ended` and with the dump and names the trigger and the exception code |
| `CELL_CAPTURE` | each log has one `crash.capture` for each process of it, with the error mode that forbids error reports |
| `CELL_LEFT` | the second start gave every dump that the first one left a record and a line `crash.previousDump`, and counted the unfinished ones that it removed |
| `CELL_NEWS` | in the cells about one instance: the lines `proc.started`, `proc.hang`, `proc.ended`, `proc.restarting` and `proc.notRestarted` of the guardian about it, and those that core logs as it hears them, each in their order; the code with which core hears that it stays off, and none in the other cells; and how many processes of audio loaded the project of the cell |
| `CELL_RUN` | the cell could not be run or its evidence not be collected; it is never a pass. If a process of the start ended before it was made to, `CELL_ENDED` is a finding beside it |

The dumps of `requestDumps` have no exception, so they name neither a thread nor a
code; the code stands in their records. The dump of a hang names neither, and its
record has no code; `proc.ended` names only the last dump of a crash or a panic,
so it names none in `hang`. Its record is written with the end and has its code
and class. A hang is ended when its dump is over; the wait of 2 seconds after a
dump (`AFTER_ITS_DUMP`) is that of a process whose crash request was accepted
([guardian.md](guardian.md)). The window list is that of the desktop on
which the command runs, read every 50 milliseconds. Titles are not read, and
windows of other programs are only counted. The window of an error report counts
whichever program it is about, so another program that crashes in the same moment
can give a finding.

The command prints a line for each cell, one for each check that did not pass and
a last verdict line. The exit code is 1 if there is a finding, otherwise 4 if
something could not be judged, otherwise 0; 3 means that it could not begin.
`c.<4 digits>/matrix.jsonl` keeps one JSON line for each cell as soon as it is
judged. It names the folder of the cell and, for each process, its program, pid
and start time and when it was made to end and had ended, in milliseconds since
1970 (UTC), also if the cell could not be run to its end. Whoever compares the
run with the event log of the machine needs these; the command itself reads
nothing of Windows Error Reporting. `goneMs` is how long after the guardian the
kit looked for processes below the root until it found none, at most five
seconds. The record has no account name, machine name or absolute path. The logs
beside it have absolute paths, and the dumps hold memory of the test programs, so
do not publish the folder.

The child of `hang` has more time because the guardian finds a silent child after
one limit (3 seconds) if it waits, but after three if it had 50 ms or more of
processor time in its silence ([guardian.md](guardian.md)). One that ran beside
other checks had 62 ms and ended 10.1 seconds after its start; 4.2 seconds are
usual. The limit is three heartbeat limits and the ten seconds of every other
end.

No process stays behind. The kit waits at most twelve seconds for an end, 21 for
that of the child of `hang`, and 40 seconds for one start, then it ends the
guardian through its handle, whose job ends the rest. It begins no cell later than
90 seconds after the start of a round, so a round ends within three minutes. If
the kit itself is ended, nothing tells its guardian to end. So the children end by
themselves, and in the cells with core and the audio engine, which do not, a third
child makes the guardian crash after 45 seconds. In `hang` every process of
test-child ends after 45 seconds, and the guardian starts it again at most three
times. On one development machine nothing was left 46 seconds later in the cells
that were tried, `product` and two about the guardian among them. With debug builds
`audioEnded` and `shellEnded` took 7 seconds each there, because the guardian waits 1
and 5 seconds before two of the restarts, `hang` took 4 and the other 26 cells together about 8.

The kit does not ask a guardian to crash unless its log says that it forbids
error reports; only the third child of the cells with core and the audio engine does not look. test-child refuses
by itself. So the matrix opens no dialog. After a fast-fail or a heap corruption
Windows starts `WerFault.exe` all the same (ADR-0027). There it ran for at most
52 milliseconds after a fast-fail and for 379 after a heap corruption. While
Windows writes a dump, the guardian lacks that error mode for some milliseconds
([crash-capture.md](crash-capture.md#limits)). So no cell makes it crash then. Of
56 guardians that were made to fast-fail while they wrote dumps, one left an event
in the Application log and a dump that Windows wrote.

`tests/matrix.rs` changes one thing at a time in made-up evidence, and one check
must fail. `each_check_of_the_crash_matrix_fails_when_its_expectation_is_wrong`
in `tests/programs.rs` does the same with real crashes: as expected they pass, and
with one wrong expectation exactly the check that it belongs to is a finding. A
new check needs a row in both.

## Checks on the shown desktop

```sh
shell-screen facts [--pid PID]
shell-screen compose --machine NAME --language ja|zh
shell-screen ime --machine NAME --app-root ROOT --shell tauri|electron --language ja|zh [--trial|--control]
shell-screen alt --machine NAME --app-root ROOT --shell tauri|electron
shell-screen picture --app-root ROOT --card VENDOR:DEVICE --rounds NUMBER --i-was-told-to YYYY-MM-DD
shell-screen picture --app-root ROOT --card VENDOR:DEVICE --rounds NUMBER --rehearsal --machine NAME
```

`shell-screen` is for the checks that need the shown desktop, and most of them need
real key input.
It is a program of its own, in `src/screen`, so neither the library nor
`slice-e2e` can send a key. `tests/screen.rs` looks for the calls of Windows and
.NET that send input in `src` and in both folders of scripts, and allows them in
`src/screen/keys.rs` only. The tests start the program on a hidden desktop, so
that one with a broken guard could not reach the user either.

**It sends keys only in the virtual machine that the caller names.** The value
`VirtualMachineName` under
`HKLM\SOFTWARE\Microsoft\Virtual Machine\Guest\Parameters`, which Hyper-V writes
into a guest, must be exactly NAME. That value stays on the disk of the guest,
also when the disk starts another machine, so `SystemProductName` under
`HKLM\HARDWARE\DESCRIPTION\System\BIOS`, which Windows writes anew at each start,
must be `Virtual Machine` too. Otherwise a command with keys ends with 3 before it
reads anything else, makes a window or starts an application. Only `guard::permit`
makes a `Permit`, and the key sender, the window and the activation of an input
method cannot be had without one. A new command that sends anything takes the same
way.

An application on the shown desktop (`page::run_shown`) needs a `Permit` too, or the
leave of the person who works on the machine. For that the command takes the day on
which it was given, as `--i-was-told-to 2020-02-29`. A day that has not come yet, or
that is more than a week ago, is refused with 3, so an old command that somebody
finds starts nothing (`src/leave.rs`).

`facts` sends nothing and shows no window, so it runs anywhere. It says whether

- the session of the program is the active one, and is not locked,
- the desktop that gets the input and that of the program are both `Default`,
- Windows lists Microsoft IME and Microsoft Pinyin for the user, both enabled,
- the process PID has the integrity level of this program. Windows drops keys for
  a window of a higher level without an error.

`compose` types into an edit field in a window of its own, so its answer is about
Windows and the input method and not about a web engine. It begins only if the
facts about the language are good. Then it asks its window to change to the
keyboard layout that Windows has loaded for the language, and
`ITfInputProcessorProfileMgr::ActivateProfile` activates the input method for the
session. Only `S_OK` counts. `S_FALSE` means that the user has not enabled it, and
the method of the windows crate reports that as a success, so `methods.rs` calls
the interface itself. If Windows does not name the wanted input method as the
active one then, nothing is typed.

It types a word 20 times: `VK_IME_ON` and K A T U for Japanese, N I H A O for
Chinese, and Enter, which ends the composition. Every second attempt presses Space
before Enter in Japanese, and instead of Enter in Chinese. A key that comes too
early is swallowed without an error or goes past the input method, so
`src/screen/typing.rs` sends no key before the field shows the one before it, and
an attempt begins with two signs:

- The field gets keys. Home, which changes nothing in it, is pressed until one
  arrives, at most five times: once before the field is emptied and once after it.
- The input method is ready. A composition begins with the first letter. If none
  begins, the letter is pressed again. If it arrived as itself, Backspace takes it
  away first. After five times without a composition the attempt ends.

**An attempt is good only if its text is the one that the plan of its keys gives,
and the input method took each key after the first letter.** The text alone is not
enough: Pinyin gives the letters back for Enter, so a letter that went past it
does not show. For Space in Japanese the text is the kana or one of a few words
with that reading, because the dictionary of the machine decides which comes first.

Both halves of a key press go to Windows in one call, with the virtual key and the
scan code. A key that went down comes up even if the program panics. If Windows
does not take its release for a second, the reason in the last line names the key
that is still down. Before each key the field must have the focus in the window in
front. If it does not, the run ends with 4 and says whether another window was in
front, of which class, or only the focus was missing. A title is never read.

Each fact and each attempt is one JSON line. In the fact `active` `profile` is what
gets the keys: its kind (`inputMethod`, or `layout` for a keyboard layout alone),
its language and whether it is the wanted one, `null` if Windows says that there is
none, or the call that failed. An attempt has

- `good`,
- `presses`: how often Home was pressed after the attempt before (`afterAttempt`)
  and after the field was emptied (`afterClear`), and the first letter until a
  composition began with it (`first`). Where nothing is swallowed all are 1,
- `amiss`: the keys after the first letter that the input method did not take, each
  with `Lost` (it never arrived) or `Raw` (it arrived as itself),
- `endedEarly`: the composition had ended before the key that was to end it, so that
  key was not pressed and the attempt is not good,
- `open` and `conversion`: whether the input method said right before the first key,
  which for Japanese is `VK_IME_ON`, that it was on, and its conversion mode. The bit
  0x0001 (`IME_CMODE_NATIVE`) stands for Kana or Chinese; without it the mode is the
  one for letters. The program does not switch Pinyin,
- `profile`, read again after the attempt,
- how many compositions started and ended,
- how many keys were sent, also if the attempt stopped early, how many arrived and
  how many of those the input method took,
- the length of the text and which fixed sample it is: `letters`, `kana`, `word`,
  `other` or `none`. The text itself is not written.

### The lyric field of a shell

`ime` is gate 1 of ADR-0015 item 11: the Enter that ends a composition must not
commit the lyric, and the next one must commit it exactly once. It starts the
application of ROOT on the shown desktop with the null output for audio, types into
the lyric test page ([shell.md](shell.md#running-it)) in the main window, and ends
it again (`src/app_case.rs`). ROOT is an app root with diagnostic programs and with
the page that the round needs:

| Round | Page | Attempts |
| --- | --- | --- |
| full | `WORK/lyric-page` | 50 for Japanese, every second one with Space; 60 for Chinese, 10 of them ended by Space instead of Enter |
| `--trial` | `WORK/lyric-page` | the first 3 of the full round |
| `--control` | `WORK/gates-page`, the [fixture page](#fixture-page) | 10, each ended by Enter |

The page of the wrong round is refused. Before the first key the facts are read
again with the process of the shell, and in shell A the line `shell.runtimeAccess`
of the guardian must have no failure, since the web engine needs that access. Then
the window comes to the front and the input method is activated as in `compose`.

The page shows all its readings in the one output `view`, as JSON in ASCII, so one
read gives them from the same moment. An attempt has these steps:

1. Escape, at most five times, until the page shows a new number, an empty field and
   no composition. This shows that the field has the focus and gets keys. The page
   counts from 1, so the first attempt has the number 2.
2. The word, as in `compose`. An attempt whose keys did not give their word is
   **void**: it says nothing about an Enter, and it is repeated. After three void
   ones the round ends.
3. The commits when the composition is over, `commits.early`. There must be none.
4. Enter, and the commits after it, `commits.all`: exactly one more. An Enter that
   never arrived in the page is pressed again, and `presses.enter` and the last line
   tell of it. The control does not press this Enter.

An attempt also shows `ending` and `enter`, the last key down as the page got it
after steps 2 and 4, and `failure`, why core refused a request.

**The page's own count proves nothing alone.** At the end core's log must have
exactly one `core.docCommitted` with `track.set` for each good attempt, under the
number of its first commit (attempt x 100 + 1), and none besides. In the control each
attempt must have that line already for the Enter that ends the composition. If one
does not, the round shows only that the judge would not have seen a wrong commit, so
it is 4 and the full rounds of that shell and language are worth nothing.

The run ends after ten minutes at the latest. If the program itself is ended from
outside, such as with Ctrl-C, the application stays, and no other run with ROOT begins
before `UtaiEditor.exe` of ROOT is ended, which takes the other processes with it.

`result.json` in the folder `media.*` of ROOT that the line `result` names holds the
checks `IME_*`, and those on the end of the application, its logs and its web engine.

### Alt with a letter

`alt` is the last sentence of gate 11 of ADR-0015 item 11. A letter with Alt reaches
a window as `WM_SYSCHAR`. One that hands it on to Windows, because it means nothing
to it, makes Windows play its default sound. The case about the
[tone in a muted window](#tone-in-a-muted-window) looks at the audio sessions of the
shell, and that sound need not have one there.

Windows tells of each such sound with `EVENT_SYSTEM_SOUND` and names a thread, also
where nobody can hear it (`src/screen/sounds.rs`). Only a sound from a process of the
shell's tree is a finding; the others are written and counted.

First two controls run in a window of the program itself, with Alt and Q, J and Z,
each five times:

- The window hands the letters on: each one must cause a sound, and the thread that
  Windows names must be the one of the window.
- The window keeps them: none may.

If a control fails, the sound is **not covered** on this machine: the run ends with
4 and starts no application, because silence would prove nothing.

Then it starts the application of ROOT with `WORK/lyric-page` as `ime` does, and
presses the same letters in the main window, first with the focus in the lyric field
and then outside it, which the button `leave-field` of the page brings about. A
letter counts only if the page got it with `altKey`, with the key code of the letter
(an input method that takes it leaves 229 there) and in the right place (`inField`).
One that never arrived is pressed again. If not all 30 count, the run is 4, but a
sound of the shell is a finding all the same.

`result.json` holds the checks `ALT_ROUND` and `ALT_SOUND`, how many letters counted
(`counted`) and whose the sounds were (`sounds`).

### Black windows

`picture` is gate 7 of ADR-0015 item 11: no window of shell B turns black while it
changes its size or its state, or when another one opens. The gate asks for 50 rounds
at a local screen of the wanted graphics card. ROOT is an app root of shell B with
`WORK/gates-page`, the [fixture page](#fixture-page). The program sends no key and
moves no mouse. A round of about twenty seconds has these steps:

1. Ten sizes within a second, down to 800 x 600 and back. The program does not wait
   for each, but looks whether the window got as small as that.
2. Maximise and restore, then minimise for a second and restore.
3. To another screen and back, if there is one.
4. Another window with the page opens, and closes again.

**It judges pictures of the windows of the application and of nothing else.**
Windows.Graphics.Capture gives them as the window manager composes them, also for a
window behind others, and draws a yellow border around the window meanwhile. They do
not show what the screen does with them. In the first round and every second one after
it, pictures are taken all the time; in the others only after each step, because a
capture that runs can change how Windows shows the window.

Ten samples follow each step, 100 ms apart, after 500 ms in which nothing is judged.
Between the sizes there is one sample for each. A sample is the newest picture of each
window: its content, less the frame of the window and 8 pixels on each side. The rest
of the surface that it lies in can hold anything and is left out. A sample is the
first of these that holds (`src/screen/frames.rs`):

- **black**: at least 99 of 100 pixels have no red, no green and no blue. Alpha does
  not count. A window that was black and gives no new picture is black.
- **stale**: there is no new picture since the last sample, although the page draws on
  every frame.
- **blank**: at least 99 of 100 pixels have one other colour.
- **good**.

One black sample is a finding. The first five pictures of black windows are kept in
the folder of the run as `black-1.bmp` and so on; no other picture is. The run is 4 if
more than a tenth

- of the samples after the steps are stale,
- of those pictures have another size than the window, since their judged part is the
  wrong one then,
- of the rounds did not show the window in its smallest size.

Blank samples change no verdict, but the last line of a pass gives their number and
that of the stale ones.

Three controls of twenty samples run before the first round and after the last one:
the black ground of the page must be black each time, the normal one never and good at
least 18 times, and the one that stands still must be stale each time. The look before
those twenty does not count, because its picture can be one from before the ground
changed. If a control fails, the run ends with 4.

**A remote session can use the same card, so before the start and before each round
everything must hold that makes a local screen** (`src/screen/display.rs`):

- Windows does not call the session a remote one (`remoteSession`, `remoteMetric`),
  its protocol is that of the console, and it is the one that the console and the
  screens show (`console`). It is active and not locked.
- The window lies on a screen at HDMI, DisplayPort, DVI, VGA or LVDS, or on one that
  is built in (`output`), and the graphics card behind it is `--card`, whose two
  numbers have four hexadecimal digits each (`card`).
- Before a round: the engine's process for graphics has loaded the driver of NVIDIA
  and no other one (`driver`).

Otherwise the program says which fact is bad and ends with 3. A black sample from an
earlier round is a finding all the same.

`--rehearsal` runs in the test machine NAME, whatever these facts say, and **always
ends with 4**: the last line says how the run would have ended. It shows that the
controls hold, that every step works and that the pictures have the size of the
windows. The screen stays on during the run without a change of the settings. Whoever
closes the main window stops it. It ends after three minutes, and 45 seconds more for
each round, at the latest. After Ctrl-C the application stays, as after
[`ime`](#the-lyric-field-of-a-shell).

`result.json` holds the checks `PICTURE_ROUNDS`, `PICTURE_BLACK`, `PICTURE_STALE`,
`PICTURE_SIZE` and `PICTURE_RESIZE`, the samples of each control (`controls`), those
between the sizes (`moving`) and after the steps (`settled`), where the first black
one was, and how long the longest look at the windows took (`slowestLookMs`). It must
stay well below 100 ms, so build the program with `--release` for this check: without
that a look at a maximised window takes about as long.

### Verdict and script

The last line is the verdict:

| Exit code | `facts` | `compose` | `ime` |
| --- | --- | --- | --- |
| 0 | every fact is good | all attempts are good | all attempts are good, or the control committed each time |
| 1 | a fact is bad | an attempt is not good | a commit too early, none or two after the composition, core's log differs, or a finding on the application |
| 3 | wrong arguments | wrong arguments, not the named machine, or a fact is bad or unknown | as `compose`, or ROOT is not right or did not start |
| 4 | a fact could not be read | the input method did not become active, no Home arrived, the field lost the front or the focus, or Windows did not take a key | as `compose`, too many void attempts, the page could not be read, or the control did not commit |

`alt` ends with 0 if every letter counted and none caused a sound of the shell, with
1 for one sound of it or a finding on the application, and with 3 and 4 as `ime`; 4
also stands for a sound that is not covered or whose program is not known.

`picture` ends with 0 if all rounds were done and no sample was black, and with 1 for
one black sample or a finding on the application. 3 stands for a missing leave, a ROOT
that is not right, or a screen that may not be judged, and 4 for rounds that could not
be done or judged, and for every rehearsal.

`screen/run.ps1` runs all this in a test machine, as the user who is logged on and
without elevation. It asks for the machine as the program does, before it starts
anything. Beside it lie

- `shell-screen.exe`, built with `--release` for `picture`,
- `machine.txt`, whose first line is the name of the machine,
- for the commands with a shell, the app roots `electron` and `tauri`, or one of them,
  and the pages `pages/lyric` and `pages/gates`. The script puts the page of each round
  into the root itself.

It runs `facts`, `compose` for each language, and then for each shell and language
the trial, after all trials the controls, and after those the full rounds. `alt`
comes after the trials of each shell. At the end comes `picture` for shell B, with two
rounds: once without `--rehearsal`, which must be refused with 3, and once with it,
which must end with 4 and say in its last line that it ended with `Pass`.

The script writes each step, how each run ended and why. The output of each run goes
to the folder `out` beside the script. So do the logs and the `media.*` folders of
each root without their sound, after each run, so that they are there also if the
script is ended from outside. A run of `compose` that does not end within five minutes
hangs, or hardly any of its keys gets an answer; the script ends it, counts it as 4
and goes on. The limit is the same for `alt`, eight minutes for `picture` and twelve
for `ime`, always longer than the one of the program itself, which ends the
application too. The exit code of the script is 1 if a run has a finding, otherwise 3,
which also means that the script could not go on, otherwise 4, otherwise 0. The run of
`picture` that must be refused counts as 0 if it was, and the rehearsal if it ended as
said above. Either counts as 1 if it ended with 0.

The machine is not as before then: the input method stays activated for the session,
and the folder `ui` of each root holds another page. So the script is for a machine
that goes back to a checkpoint. `tests/screen.rs` runs it with other programs in the
place of `shell-screen`, so its order, its pages and what it keeps are tested without
a key.

## Start expectations and durable results

Each start's `result.json` and the invocation's `run.json` identify the
selected `shell`. Electron's `roundTripUs` comes from the release shell.

After the guardian is launched, a planned child that fails readiness is
APP_NOT_READY, including a shell engine or pin refusal, a missing
core.connected within forty-five seconds, or a child ending during startup.
The check names the child, its proc.ended location when present and the
retained last log lines in startup-failure.json. Cleanup explicitly ends and
waits for members and scans the app root for ten seconds before desktop
closure. Arguments, missing programs and denied prelaunch calls remain exit 3.

CONTROL_LEAK judges the complete start: exactly five expected ceiling findings,
optional budgets only on those links, and no other finding or finding check.
Its application exit remains 1. Each invocation writes run.json in its
relative drill run folder and prints a last verdict line with every start's
exit and expectation, and the whole run's expectation. That line is the drill
verdict. Plain and tapped expect no finding; control expects CONTROL_LEAK to
pass. A later start that cannot begin is retained with COULD_NOT_BEGIN.
Root-survivor skips are recorded as missing evidence. Exit severity is 1 if
any start found a problem, otherwise 3 for inability to begin, then 4 for
missing evidence, otherwise 0.

A guardian left running after successful activity gives GUARDIAN_LEFT_ALIVE
before cleanup ends it. Cleanup and final judgement errors retain earlier
checks, continue independent work and are findings. Desktop closure precedes
the final result write. Only exact duplicate findings are removed.

While waiting for playing, stream.openFailed gives SOUND_OPEN_FAILED with the
line's code, and a page failure gives PAGE_PLAY_FAILED with the reading's code.
Page readings allow two seconds for the shell's notice relay and retain the
last value and elapsed time. Renderer reload checks the same handle's window
id, kind and parameters before and after; browser runs retain those readings
as well.

Every window command supplies the shell pid. The driver rejects an element
whose ProcessId differs with notFound before reading or acting on it.
Process preflight refuses only readable images below ROOT and records
unreadable matching names as notes. Unreadable creation times are never
stable identities, and a whole-machine survivor scan pauses one hundred
milliseconds between snapshots. A missing-evidence process check does not
prevent independent membership and tree checks from being reported.


The drill requires guardian.started diagnostics true. A false diagnostics flag
is COULD_NOT_BEGIN and exit 3, decided before waiting for child readiness;
cleanup still ends and waits for members and scans ROOT. This build refusal
is the sole exit-3 case after guardian launch. The outer readiness allowance
is the sum of all planned readyTimeoutMs values plus fifteen seconds from
launch, so the guardian can enforce each child's own timeout.
APP_NOT_READY identifies the first planned proc.ended or proc.readyTimeout
after guardian.started, rather than the last child ended during cleanup.

Each polled page read uses the whole start deadline and its normal command
limit. Reads follow one another for the two seconds of the relay window, and a last one
begins after it, so that a stop of the kit itself is not taken for a slow page;
an in-flight read may finish later without losing the driver. A stale value
is a page finding with the last obtained value and elapsed time. If every
read fails, the last read error fails the step as STEP_FAILED; an empty
invented reading is never judged. Driver loss still uses the command limit
plus ten seconds, independently of the longer start deadline.

RealPage attach retains that start deadline through its driver watchdog.
A ping completes script startup before the first-window wait begins. It has
a thirty-second command limit, so the driver counts as lost when a cold
PowerShell start takes more than forty seconds; later pings keep one second.
The first-window wait is capped at thirty seconds. Fixture parameters for
the script and the first-window cap exercise the same attach path with a cap that is
over at once and a long answer margin, and a later ping proves that the driver
survives the cap.

Recording length uses the endpoints of all captured packets. The first
packet starting at or beyond the judged span end closes coverage across
that boundary only when the gap is no more than ten milliseconds. Its
flags and frames are not judged. Thus a tiny boundary gap is covered;
a gap over ten milliseconds is SOUND_COVERAGE, while a recording that
really ends before the span is SOUND_RECORDING_SHORT. Frame offsets and
loud-frame ends use the capture rate, including when stream.open has a
different rate; only the tail limit uses stream.open rate and buffer size.

Recorder completion is a pure fold over the recording and the loop, Stop
and Reset outcomes. It retains every collected packet and appends call
and status evidence in that order, with finished false on any failure.
First-Play attribution uses the first stream.open even when another
endpoint opens later. Its check records streamSnapshotSeconds, the time
spent reading and parsing the audio log synchronously at stopped arrival.

Unreadable rows of our program names are collected directly from either
snapshot, once per pid, including rows whose creation time and image both
failed OpenProcess. Stable readable identities still govern membership
and tree checks; PROCESS_UNREADABLE does not suppress those checks.
A process that ended after the listing is not a row: OpenProcess finds no
process for its pid (error 87), or an open handle keeps its object and its
exit code is no longer `STILL_ACTIVE` (its image query then fails with error
31); a process that ends with the code 259 stays a row. An ended
process is neither a live member nor a survivor, and the job answer lists
only live ones; any other failed query stays an unreadable row.

The library sequences starts and writes run.json. A nonempty root causes
remaining planned starts to have START_SKIPPED with exit 4. A missing or
nonnumeric exit also counts as 4. A COULD_NOT_BEGIN start is retained, and
no later start is included. Run severity stays findings, refusal, missing
evidence, pass. Control-mode rehearsals exercise the actual start's final
CONTROL_LEAK check with an additional STEP_FAILED; pure five-end controls
separately pin its exact expected finding set.

Guardian cleanup receives the actual activity outcome and running status.
Only a finding is retained: activity that already failed does not acquire
GUARDIAN_LEFT_ALIVE simply because cleanup still has to end its guardian.

The CI runner builds the plain tests and the diag-programs programs target
separately with --no-run before their test steps, using exactly each step's
features and target selection. Each build gets 900 seconds; each test step
gets 600 seconds and reuses its compiled kit. A separate machine-build
compile-checks the machine target without running it. The first and last
acceptance step logs are retained to verify no kit compilation occurs in
either test step. A cold hosted CI trial is still required before adoption.
