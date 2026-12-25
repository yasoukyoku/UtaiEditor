# Guardian and process supervision

`UtaiEditor.exe [--plan <path>] [--app-root <absolute path>] [--run-id <32 lowercase hex digits>]`

A user starts it without arguments. The app root defaults to the executable's folder, the
run id to `RunId::generate`, and the plan to the one of the current version (below).
An app root whose path is not valid Unicode, which Windows allows, is refused like an
invalid argument: the children and the logs get the path as a text.
Invalid arguments and every other failure
before the first child exit with 1, and a window tells the user of them if
somebody is there to see it ([report-window.md](report-window.md)). With
`--report` as its first argument the program is no guardian but the process of
that window. The guardian
starts the crash client ([crash-capture.md](crash-capture.md)) before parsing
arguments. That sets the error mode
`SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX`. Its
children inherit the mode, which keeps Windows Error Reporting away from a crash
(ADR-0027 item 1). A process can change its own mode; the web engines of the
shells do so in some of their processes. The guardian gives the flag against the
error reports back ([crash-capture.md](crash-capture.md#the-error-mode-of-the-whole-job)).
A crash or a panic of the guardian itself leaves no dump, because the guardian is
the one that writes the dumps. A panic is in its log as `guardian.panic`.

A test harness chooses its own run id and passes `--run-id`, so it knows the
pipe names before the guardian starts. This use of an explicit run id is settled.

The current version (ADR-0018 item 15a) is the one that `app/current.json` below the app root names. Without `--plan`
the guardian reads this file and takes the plan `app/<version>/plan.json`:

```json
{"version": "0.0.0"}
```

`tools/dev/app_root.py` writes the file. The guardian ignores other fields. It takes a file of at most 64 KiB, with or
without a byte order mark, and a version that is one name of a folder (`check_name` of
[utai-storage](storage.md#names)), so nobody can lead it out of `app` with that file. Another program that holds the
file has 1 s to let go of it.

The guardian never looks for another version, because nobody has said that one is whole. Until it has found the plan it
makes nothing on the disk, neither a folder nor a log: the program can lie alone in a folder that is no app root. So if
the file is missing or damaged, or if the plan is missing, the window is all that the user has. It says that a part of
UtaiEditor is missing, or, if Windows did not let the guardian read the file, which file that is and the number of the
error ([report-window.md](report-window.md#a-guardian-that-could-not-start)). What `app/current.json` holds and the
names in `app/` tell the rest of the cases apart. A program that started the guardian with streams reads all of it on
stderr.

Once the plan is there, and always with `--plan`, the guardian makes its folders and its log before it reads the plan.
So that log says what is wrong with a damaged one.

A plan names the children in the order of their start:

```json
{"children":[{"role":"test","instance":"first","exe":"test-child.exe","args":["connect","--done-after-ms","200"],"env":{},"connects":true,"readyTimeoutMs":30000}]}
```

An executable is absolute or relative to the app root. After joining, it must
be absolute and have a parent folder, or the plan is `STORAGE_CORRUPT`.
Arguments and environment
values may contain spaces and Unicode. Roles preserve the contract's extensible
string values. Instance names are case-insensitively unique, 1-32 ASCII
letters, digits, underscores or hyphens, excluding Windows device names, `guardian`
and `report`: the log files of these names are those of the guardian and of its report
process.
Unknown fields, reserved environment names and invalid values make a plan
corrupt (`STORAGE_CORRUPT`); unreadable plans use `STORAGE_CANNOT_READ`.
`args` and `env` default to empty, `connects` to true, `readyTimeoutMs` to
`READINESS_TIMEOUT_MS` and `stdout` to `text`. An empty plan exits successfully.
`heartbeatTimeoutMs` gives a child another limit for its silence than its role
has, for tests and diagnosis. It must be at least 3000 ms: silence is counted in
looks about half a second apart, and a healthy child beats once a second.
`restart` is `never` (the default) or `onFailure`; see "Starting again" below.
`onFailure` needs `connects: true`: a child without a link cannot say goodbye,
so each of its ends would count as a failure.
In the plans of the assembled application audio and the shell have `onFailure`, and
core keeps `never` (ADR-0030 item 1); the shell has 300000 for its `readyTimeoutMs`
(ADR-0039 item 2), and the others keep the default. A test of `plan.rs` reads these plans.

With `stdout` set to `jsonLines`, a child that has no access to files hands over
its log: each line of its stdout that is whole, valid UTF-8 and a JSON object
with the texts `t`, `lvl` and `evt` goes unchanged into
`logs/<instance>.<run8>.<n>.jsonl`, the file that the child would write itself.
Such a line may have 256 KiB. Every other line goes into the stdio file as with
`text`, and only those appear in `lastLogLines`; so does an event that cannot be
written to its file, which is then reported once the child has ended.

The guardian creates `logs/` and `data/temp/` under the app root. Each child runs
with the app root as its current directory. JSON logs are
`logs/guardian.<run8>.<n>.jsonl`; captured child streams are
`logs/<instance>.<run8>.stdio.<n>.log`, starting at zero; each of their lines,
like each of `lastLogLines`, starts with the time at which the guardian read it
([logs.md](logs.md#captured-lines)). Files rotate before a
line would cross `LOG_ROTATION_BYTES` (currently 16 MiB). Oversized lines occupy
a file alone. Files are created exclusively and never overwritten. A log begins
above the highest index of its chain in the folder, so a later start of an
instance in the same run, such as a restart, writes files of its own after those
of the earlier starts, and the order of the indexes is that of time. A name that
is taken all the same is skipped. A name that another log is deleting counts as
taken, at most four times in a row (`LAST_FILES_KEPT` and one), because a folder
that refuses to create files gives the same error. A log that finds 1000 names in
a row taken cannot open its file.
A log keeps its first file and its last three (`LAST_FILES_KEPT` in `utai-log`):
when it rolls, it deletes the oldest file of its own after the first, never one
of another start. A file is opened so that other programs may read it but not
delete, rename or write it, and the first one stays open until the log ends, so
a run that is still writing cannot look ended to anybody who probes it. A file
that another program holds when the log wants to delete it stays.
Library constructors accept smaller rotation limits.

After `guardian.started` and `crash.capture`, and before it reads the plan, the
guardian deletes the logs of old runs and says so in `logs.swept`
([logs.md](logs.md#old-runs) has the rules and the fields). The start goes on
whatever happens there.

Each JSON line has `t`, `lvl`, `role`, `pid`, `tid`, `run`, `evt`, `msg`, `f`, and
optional `code` and `lost` ([logs.md](logs.md#a-line)). `t` is local RFC 3339 time with milliseconds and the offset at
the captured instant, based on `GetSystemTimePreciseAsFileTime`. Text owned by
the program and top-level field names in `f` are ASCII; nested data, including
nested object keys, remains UTF-8. Each
completed line reaches the OS in one unbuffered write, under a mutex, without
a disk flush. The timestamp is captured while holding that file mutex, preserving
capture order within each file. This promises immediate visibility, not survival of power loss.

The child environment starts with the parent's, preserving hidden drive entries.
Names and removed prefixes use Windows ordinal case-insensitive comparison.
All inherited `UTAI_*`, `WEBVIEW2_*`, `COREWEBVIEW2_*`, `MSEDGE_*`, `EDGE_*`,
`ELECTRON_*`, `NODE_*`, `CHROME_*`, `GOOGLE_*` and `ANGLE_*` entries are removed,
and so are the variables in `REMOVED_NAMES` (`src/plan.rs`): all of them change
how a web engine, its graphics layer or its script host starts, or the time zone
of one child's log. `MSEDGE_DUMP_LOCATION`, for example, moves the crash dumps of
the WebView2 runtime out of the app root (measured on Windows 10 and Windows 11
with 158).
The guardian then sets `UTAI_RUN_ID`, `UTAI_ROLE`, `UTAI_INSTANCE`,
`UTAI_PARENT_PID`, `UTAI_PIPE_GUARDIAN`, `UTAI_PIPE_CORE`, `UTAI_PIPE_AUDIO`,
`UTAI_APP_ROOT`, `UTAI_DATA_ROOT`, and `UTAI_LOG_DIR`. The three pipe values use
the protocol prefix, full run id and suffix constants. `TEMP` and `TMP` point
to `data/temp`; `UTAI_DIAG=1` is added only when diagnostics are active. Shell
children also receive `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` pointing to `webview2`
beside their executable (ADR-0015 item 8). Plan environment entries are applied
last and cannot name any of these variables or removed prefixes.
`UTAI_CRASH_SOCKET` is the socket of the dump server in `data/temp`, and is not
set while no server listens. `crashChannel` in `proc.started` says whether the
child got it. The server, its files, limits and events are in
[crash-capture.md](crash-capture.md#the-dump-server-in-the-guardian).

Right before a shell child is started, the guardian checks the `webview2` folder
beside its executable, if there is one (ADR-0015 item 10): `S-1-15-2-1` and
`S-1-15-2-2`, all application packages and all restricted ones, must have read
and execute access to the folder and to every entry in it. What is missing is
added to the entry's own access list, and links are not followed. The entries of
that list stay, while what it inherits is renewed from the folder it is in now.
Every entry is read, because a file that was moved in from another folder of the
volume keeps its old access list and no grant on the folder reaches it. An entry
that lacks the access is not changed if it denies any of it to these two, or if
it has no access list at all. An ordinary app container could still open a file
that has the grant and such a denial (measured on Windows 11), so a report does
not prove that the engine is blocked. Nothing is checked on a volume without
access lists, such as FAT and exFAT; the number of entries is then 0.
`shell.runtimeAccess` logs the folder, the number of entries, how many access
lists were changed (usually only that of the folder, because the rest inherits
from it), how many entries failed, and the time. If any failed because they deny the access or could not be
read or changed, `guardian.failed` has `SHELL_RUNTIME_ACL_FAILED` with the path
and the OS error of the first; the others are checked all the same. The shell is
started in any case: whether the engine needs the grant depends on its version
and on Windows.

One unnamed, non-inheritable job has only `KILL_ON_JOB_CLOSE`; the guardian never
duplicates its handle. `CreateProcessW` creates each child suspended and inside
the job, with no console window, a Unicode environment and extended startup
information. Its job list holds that job, so no child exists outside it, even
when the guardian ends during a start; if the job cannot take the child,
`CreateProcessW` fails. For a shell the list has a second job, which then lies
inside the first ("The processes below a shell" below). Its handle list contains
exactly NUL stdin and the stdout/stderr pipe write ends. Both pipe ends start
non-inheritable; only each child's write end is then made inheritable. So several
children can be created at the same time, and none gets a handle of another one.
`Job::create` gives the child while it is still suspended, with its creation time
read and with the flag against error reports in its error mode
([crash-capture.md](crash-capture.md#limits)). The guardian then holds its identity
and writes `proc.started`, and only then lets it run (`Suspended::run`): a hello
never arrives before its identity is held. The records lock covers only
registration and that write. A process that is dropped instead ends without having
run. If its creation time or its output cannot be read, the start has failed, and the
process is terminated and waited for at most five seconds; the error preserves the
original call and any termination or cleanup-wait failure.
Executable paths are absolute and command-line quoting follows
`CommandLineToArgvW`. A caller mixing supervisor starts with std process starts
in the same process must serialize them: std inherits all inheritable handles.

Spawned and InJob occur together, because the child is created inside the job,
and Running follows once its identity is held. Ready
means the guardian handshake completed, or Running for a non-connecting child. A
child of the role `shell` that connects is Ready only when it sends
`shell.ready`, which means that its main window is on the screen: a handshake
says nothing about the web engine, which takes most of the time of such a start.
The next child starts after Ready, actual process exit, or the readiness timeout
measured from the moment when the loop lets the process run, immediately after the
`proc.started` write. The time in which Windows loads the program counts too, because the
next child does not wait longer for a slow disk. A timeout does not terminate the child.
Start failures count as ended and the next entry is attempted.

One loop on the main thread supervises (`Supervision` in `src/runtime.rs`). The
other threads tell it over one channel that a process has been created, that a child
is ready, that its process has exited, and what belongs to its end. One turn takes
everything that happened, looks after the children, the processes below a shell and
the error modes of the job if 500 ms have passed since the last look (`LOOK_EVERY`),
and starts one child at most. Then the loop waits for the next event or the next
thing that is due.
`src/restart.rs` holds what does not need a process or a clock: which instance runs
and which one starts next. The loop ends as soon as nothing runs and nothing is left
to start, without waiting for its next look. The loop itself writes the crash records
of an end and then `proc.ended`; after that the guardian lets go of the process. It
also names the dump of a child that hangs and writes its record, and trims the crash
folder. Every other start, look and end waits meanwhile, so a disk that does not
answer there holds up the whole supervision. An end also waits while the
dump server trims the folder after the dump of a process that the guardian did
not start. The server names the dump of a crash without holding up the loop.

Each start has a thread of its own, the waiter (`Start::run`). It checks the folder of
the web engine before the start of a shell, opens the output files of the child,
creates its process, hands that to the loop, and then waits for its end and its
output. Windows can read much of a program before `CreateProcessW` returns: from a
drive with 4 MB/s that alone took over two minutes (measured on Windows 11). So the
loop never waits for a creation:

- Only the loop lets a process run. The order of a start is `shell.runtimeAccess`,
  the creation, `proc.started`, the first instruction of the process, and then its
  first word on the pipe.
- After 10 s of a creation `proc.creationDelayed` (warn) names the instance once, with its
  `role` and `instance` and `elapsedMs`. Until then nothing in the log says what the
  guardian waits for.
- An instance whose process is being created counts as one that runs. It has no limit
  and is not started again before its creation is over, so there are never two of it,
  and at most as many creations are under way as the plan has entries, and one more for
  the report process. The next first start waits for it; the restarts of other instances
  do not.
- A dump holds up no creation, and no creation holds up a dump
  ([crash-capture.md](crash-capture.md#limits)).
- When the end of the program begins ("The end of the program" below), the loop starts
  nothing more. A process whose creation ends after that ends without having run. No line
  says so, but `proc.creationDelayed` names each instance whose process is still being
  created when the end begins, however long that has taken by then.
- If the creation fails or its thread panics or cannot be started, there is no
  `proc.started`, only `proc.startFailed`. That line follows a `proc.started` if
  Windows does not let the created process run; it is ended then.

No failure of one child ends the loop. If a waiter fails or panics while it waits for
the end of its process, `proc.ended` has an `error`, and the process is ended if it
still runs.

A child with a link to the guardian (`connects`) has to send `session.heartbeat`
(ADR-0039 item 1). Core sends it from its dispatch loop and the audio process
from its dispatcher, so a beat shows that the thread that does the work still
comes round. The session thread keeps the newest one in the record of the child,
and the next look takes it (`src/hang.rs`). A heartbeat that cannot be read does
not count; `session.heartbeatInvalid` (warn) says so once per session, with the
fields of the child and the `error`. `Watch` in `utai-supervise` decides
whether a silent child hangs. It gets the time between two looks and reads no
clock:

- A new process belongs to the loader of Windows at first, which reads the program and
  the libraries that it needs, from a slow disk for minutes. No code of the child has run
  then, so its silence says nothing. `Process::is_loading` asks the loader itself. The
  processor time cannot tell it: a process that waits in its loader has used 0 to 16 ms,
  and one that runs and waits from its first line on 0 to 31 ms (measured with our
  programs on Windows 11). After 10 s `proc.loading` (warn) says once that the child is
  still being loaded, with its fields, `elapsedMs`, `cpuMs` and `privateBytes`; one of
  the last two is missing if it is not known. After 120 s (`LOADING_LIMIT`), or after the
  time of its start if that is longer, as for a shell, the child hangs: the loader can also
  be stuck for a reason that does not pass.
- From then until it is ready a child has the time of its `readyTimeoutMs`, but at least
  3000 ms: a shorter `readyTimeoutMs` lets the next child start early, but gives
  no hang in the first seconds. This time begins with the first look that finds the
  child loaded, so it has nothing of the time in which Windows created and loaded the
  process. Once the child is ready, its limit is `heartbeatTimeoutMs` (10 s), for a worker
  `workerHeartbeatTimeoutMs` (30 s).
- The start of a shell hangs when that time is over, whatever processor time the
  shell had: a start that is only slow waits for the disk and for the processes of
  its web engine, which its own processor time does not show. The shell beats from
  its handshake on, but its beats count for nothing before it is ready, so one that
  beats and never shows a window does not go on for ever.
- At any other limit a child hangs if it had less than 50 ms of processor time in its
  silence, because it then waits for something, or at least as much as the limit
  is long, because it then had its time and did not come back. In between it may
  only get too little of a loaded processor, and it hangs after three limits. So
  does a child whose processor time cannot be read.
- A step that a heartbeat announces with `busy` is used up before the silence
  begins, up to `readinessTimeoutMs` (30 s). Its length is `untilQpc` less
  `sentQpc`, by the clock and the frequency of the sender.
- If more than a second passed between two looks, the guardian did not run
  itself: the machine slept, or somebody held the guardian. That time counts for
  nothing, and every silence then begins again. Only the time of the loader and that of
  the start of a shell go on from where they were.
- A child under a native debugger, or one whose threads are all suspended, is not
  judged. The guardian asks for this from half the limit on, and its silence then
  begins again. So a child that is let go has at least half its limit to beat.

`proc.hang` says once per silence that a child hangs, and once more after each
dump that waited for its file or its turn or was stopped for a request, as far as
dumps are left (see below). It has the level error because
no healthy child does. `silentMs` is its silence, `cpuMs` its processor time in
it, which is missing if it is not known, and `action` is `end` if the guardian
ends the child when it is still silent after its dump (its plan entry says
`onFailure`, or it is stuck in its own crash), else `report` (ADR-0013 item 27,
"A child that hangs" below). `proc.recovered` has the whole
`silentMs` when such a child beats again, becomes ready or is loaded after all; from
then on a new silence can be judged again. `proc.unwatched` says once per silence why a
child is not judged, with the `reason` `debugger` or `suspended`. The watch ends with
`session.done`, with the process and when the end of the program begins; a link that
breaks does not end it. `longestSilenceMs` in `proc.ended` is the longest
silence since the child was ready, or since its first line if it never was, or since its
start if it was never loaded, in steps of about half a second, and shows how near a
healthy child comes to its limit.

Both shells have a link to the guardian and are watched like core and audio. A shell
whose plan entry says that it does not connect, as in the cases of the drill kit, has
its link all the same, but nobody watches it: it is Ready once it runs, no limit of its
start and no silence of it counts, and its beats are only measured. `session.beats`
(info) says at the goodbye of a shell that was ready, or at the end of its link
without one, how many heartbeats came since `shell.ready` (`count`) and the largest time
without one (`largestGapMs`): between two of them by the clock of the shell, and before
the first and after the last one by that of the guardian. It says nothing of the start,
whose beats do not count. What the shell reports about itself, `shell.pinCheck`,
`shell.refused` and `shell.rendererGone`,
is logged as `session.reported` (info) with the fields of the child, the `method`
and the `report`. The shell's own line about it has the level. If a shell ends while
its link is still read two seconds later, these lines can follow its `proc.ended`.

After `proc.hang` the guardian writes a dump of the child from outside, at most
`PANIC_DUMPS_MAX` for each child, on a thread of its own and for at most
`DUMP_WAIT_MS` and one second, counted in looks
([crash-capture.md](crash-capture.md#the-dump-of-a-process-that-hangs) tells how,
and what follows a dump). During a dump of a snapshot the child runs on, and its
beats count as before. A dump of the process itself (`live`, and the dump of a
snapshot that could not be taken) can hold every thread of the child until the call
that writes it returns; in the tests it mostly did while it waited for its file. If
that call does not return within the limit, its thread is left to itself and can
still hold the child: such a hold is no suspension for the
watch, which judges the child again, nor for its end, which also lets that dump
return. A child whose crash request was accepted has no beat any more: one of its
threads can hold it in its crash while another one goes on beating, so it gets no
dump of a hang and is ended (below). The end of a child waits for a dump that is
being written, at most until that limit, so that its record has the end.
`guardian.exiting` stays the last line also when a dump thread never comes back,
because that thread writes nothing into the log.

A child that hangs (ADR-0013 item 27). The guardian ends it with
`hangTerminatedExit` (0x20550010) when its dump is over and it is still silent,
if its plan entry says `onFailure`; under `never` it stays reported until it beats.
A child whose crash request the dump server has accepted is ended in every role
and under either value, once the watch finds it silent (its beats no longer count),
also when it was found to hang before it crashed, and once the server writes no
dump of it any more and was done with the last one 2 s ago (`AFTER_ITS_DUMP`): the
server would lose the dump of the crash otherwise, or the process the code with
which it ends after its answer, and the server ends a process whose crash dump
takes too long itself. A request that is still open after 68 s (`OPEN_AT_MOST`)
was forgotten by a dump server that ended, and holds off nothing.
The guardian ends a child only in a look, under the lock under which the session
notes `session.done`, and only if no goodbye came and the process still runs. One
that beats again before that look is not ended. One to which a native debugger is
attached, or whose threads are all suspended by somebody else than a dump of its
own, is not ended while that lasts; then it has half its limit to beat, as the
watch gives it, and it is ended if it is still silent then. A
dump that waited for its file or its turn first gives the child another limit, as
before, and a child under `onFailure` that has had all its dumps is ended without
one. The record of
the dump of such a child is written with its end, so it has the exit code and the
class; if the child beats before its end, the record is written at the next look.
An end that fails because the process has just ended by itself is not logged. The end has the class `hang` if the guardian ended it and the code is
0x20550010; a child that was stuck in its own crash keeps `nativeCrash`.
`docs/dev/crash-capture.md` has the table of what follows a dump, and the notes of
the race with a crash of the same process.

If the process has not gone 10 s after the guardian tried to end it, counted in
looks, `proc.notEnding` (error, `PROC_NOT_ENDING`) has its fields and the `error`.
A disk that does not answer, a call that hangs in a driver, or a debugger that does not
answer can cause this, and so can an end that failed. The
guardian then gives the process up: its waiter reports an end without a code, and
`proc.ended` (error, `PROC_NOT_ENDING`) has no `exitCode` and no `endClass`. If the
earlier end failed, the guardian tries it once more before that line. Nothing is started
in its place as long as the old process may still run, because there would be two of it.
This sets no failure of the guardian.

It can still go (ADR-0039 item 3). The guardian keeps its handle and asks it in each look
for the exit code. It does so without a limit of time: a look costs one question, and the
wait for a disk can take minutes. When the process has gone, `proc.gone` (info) has the
fields of the child with `exitCode` and `exitCodeName`, and no second `proc.ended` comes for
it. Then the plan decides as after every other end with that code: a child under
`onFailure` starts again within the same restarts, and a start that was never ready counts
once. The same holds for a child whose waiter failed. The end of the program does not
wait for such a process, and one that goes after that has begun starts nothing. Nor does
the loop go on for it alone: the end of the job is the last thing that can end it.

Starting again (ADR-0030 item 1). An entry with `restart: onFailure` is started
again after a failed start and after every end except a clean exit (code 0 with
`session.done`, and no crash) and a refusal: an error exit, a silent exit, a crash
and a hang all count. A refusal is the end of a shell with `shellPinRefusedExit`
(0x20550001) or `shellRuntimeMissingExit` (0x20550002): it has read that something is
wrong or missing, and its next start would read the same (ADR-0015 item 8). A shell
that could not read what it checks exits with 1, which is no refusal.
At most `restartMax` (3) times in any `restartWindowSec` (300 s): a restart
counts while less than the window has passed since it was decided, as in the
budget of the Tauri shell, and only time resets the count, or, for the shell, the user
(`proc.startAgain` below). The first restart in a
window comes at once, the second after 1 s and the third after 5 s. After an end without
a code (a waiter that failed, or a process that was given up) nothing is started before
the process has gone (above).
An instance also stays off after `neverReadyStarts` (4) starts in a row that failed
or ended before it was ready. How long they took does not matter: failures about
100 s apart never use up the restarts of a window. Only readiness (`proc.ready`)
sets this count back.
Each instance has a budget and a count of its own. A restart waits for no other
start, and no first start waits for it; it has no `proc.readyTimeout`. Each start is
a process of its own, with its own pid, start time and stdio file. Under `never`
(the default) no instance is started again by itself. No line says so, but core hears why
(ADR-0029 item 2).

- `proc.restarting` (info): `role`, `instance`, `attempt` (the restarts in the
  window, this one included), `budgetRemaining` (those that are left in it; an
  instance that is never ready can stay off before they are used up) and `backoffMs`.
- `proc.notRestarted`: `role`, `instance` and `reason`, only under `onFailure`.
  `clean` is info; the others are error, with a code and an `error`: `refused` has
  `PROC_STAYS_OFF` with the parameter `component` (the role); `unknown` has
  `PROC_NOT_ENDING` with `component`, and holds until the process has gone; `neverReady` has `PROC_NEVER_READY` with
  `component` and `starts`, all of its last starts that were not ready; `spent` has `PROC_RESTART_BUDGET_SPENT` with `component`, `restarts` and `minutes`.
  The first reason that fits counts, in this order, so four starts that were never ready
  are `neverReady` also if they failed so quickly that they used up the restarts.
- `proc.startAgain` (info): `role` and `instance` of the shell or of audio, of which the
  user has asked for one more start: of the shell in the report window, and of audio in a
  window of the shell ("What core asks for" below). That is due at once, under either
  value and after every end but one without a code whose process has not gone: there could
  be two of it. The restarts of the shell and its starts that were never ready count no more then.
  Those of audio still count, so as long as they do, one press gives one start (ADR-0013
  item 25e).

The windows of the shell. The first shell of the plan tells the guardian with
`shell.windows` which windows it has open and where, after each change. The guardian
keeps the last word in memory and writes it nowhere: the windows are those of this run.
One that cannot be read changes nothing (`session.windowsIgnored`, warn). Nor does one
that comes before `shell.ready`, because nobody has seen those windows. A shell asks
with `shell.windowsBefore` what it is to open. For the first start in a run that is
nothing, and for the first restart in a window of `restartWindowSec` it is every window
that was open. For each later restart in it, and for the start that the user asks for,
it is the main window alone, since another window may be the cause of the ends. What a
start is to open is settled before its process runs, so what the process tells later
does not change the answer. The numbers of windows go on in every case (`next`).

If that is nothing, no window was open in this run, so the user still waits for the
first one, and it is to come up in front of all others ([shell.md](shell.md)). Windows
gives that right to the guardian, which the user has started, and not to a process that
the guardian starts. So right before this answer the guardian hands it on to the shell
with `AllowSetForegroundWindow`; before that the shell has no windows yet, and Windows
refuses it. `shell.toTheFront` (info) says so, with the fields of the child and with the
`error` if Windows has refused it, as when the user has done something else since the
start. A shell that starts again after its windows were open gets nothing. For this the
guardian loads `user32` at its start, as an ordinary program with windows does; without
that library it has no such right itself
([report-window.md](report-window.md#libraries)).

The loop ends when no child of the plan runs, none waits for its restart, none is
left to start and no report waits for an answer of the user, or when the end of the
program is over (both below).

The processes below a shell. Each start of a shell has a job of its own inside the
one of the guardian (`src/tree.rs`). The processes that a shell starts, such as those
of its web engine, can go on after its end, and then they can hold what the next
start needs for itself, such as the data folder of the engine. So the guardian ends
all that is left in this job, with the code 1, as soon as the shell has exited without
having been closed. Neither the guardian nor another child is in it. No dump of a
crash is lost, since that is read from the shell itself, which has ended by then. A
dump of a hang needs the clone of the shell, which is in this job too: while one is
being written, the job ends only with the last step of the end of the shell, which
waits for that dump.

A shell was closed if it said goodbye and exited with 0. So after an exit with 0 the
guardian first reads what the shell has sent, for 2 s at most (`DRAIN_GRACE`). No start
follows then, and the engine gets time to end in order, because it still writes what the
pages have stored: WebView2 was often gone within 3 s, but on a busy machine it also took
27 s, and one that was ended at once lost up to 17 s of that. "The end of the program"
below says how long this job stays open.

The next start of that shell waits until those processes have ended, 5 s at most
(`LEFT_WAIT`), and the loop goes on meanwhile. The job stops counting a process before
that has closed its files, so the guardian holds a handle of each process and waits
for its end. With WebView2 on a machine whose processors were all busy, the lock file
of the data folder stayed up to 0.8 s after the job was empty, and a few times a
process of the engine took more than 5 s to end. If some have not ended in that time,
`job.notEmpty` (warn) names them, and the shell starts all the same. If the shell itself
was given up, the 5 s begin when it has gone.

Before the guardian ends the job, `job.leftRunning` (info) names the processes that
still run in it. So after a start that hangs the log says whether its web engine was
there. Both lines have the `role` and `instance` of the shell and `processes`, each
with `imageName`, `pid` and `processStartTime`, or with `pid` alone if the guardian
could not open it.

In each look the guardian finds the processes that are new in this job, except while
a dump of a hang of the shell is written, also one that was left to its thread, because
the clone is new too. It logs `job.memberEnded` (info) for those that have ended:
`role` and `instance` of the shell, and `imageName`, `pid`, `processStartTime`,
`exitCode` and `exitCodeName` of the process. Until the shell has said `shell.ready`
that is every one, because a start that fails may have failed for it, and from then on
only one whose code is not 0. What counts is when the guardian looks: a process that
ended with 0 between the last look and `shell.ready` has no line. A process that lives
shorter than the time between two looks (500 ms) can be missed altogether, and one
that the guardian cannot open always is. One that ends after the shell has no line.

What core hears. Every child in the role `core` that has a link to the guardian
hears what becomes of the other children, over the session that became ready last:
`proc.started` when a process of another instance has started, `proc.ended` when
one has ended, and `proc.restarting` when an instance is started again, each after
the line of the same name. A core hears them from its readiness on. Then it first
hears the last word about every other instance, in the order of the plan:
`proc.started` of one whose process runs, `proc.restarting` of one that waits for
its restart, the last `proc.ended` of one that stays off, and nothing of one whose
first start has not come yet. It hears nothing about itself.

A shell hears one thing of all this: the `proc.ended` of a core that has an `error`, at
once or, if core stays off already, as soon as the shell has its link to the guardian,
whatever the plan says of its `connects`. That core has gone a shell sees by itself, and it
looks for the next one; that none comes any more, and why, only the guardian knows. The
shell tells its pages in `shell.coreLink` ([protocol.md](protocol.md), "Relays"). Children of
other roles hear nothing of all this.

`proc.ended` has the fields of its line except `processStartTime` and
`longestSilenceMs`, and an `error` of its own, which is there whenever the instance
stays off, except after a clean exit: until UtaiEditor starts again, or, for the shell and
audio, until the user asks for another start, or, with `PROC_NOT_ENDING`, until the process
has gone. Under
`onFailure` it is that of `proc.notRestarted`. Under `never` it is `PROC_NOT_ENDING`
after an end without a code, `PROC_START_FAILED` (`role`, `call`,
`os_error`) if the start failed, and `PROC_STAYS_OFF` after any other end. A child
without a link cannot say goodbye, so its exit with code 0 is a silent exit
and has `PROC_STAYS_OFF` too. A goodbye counts whatever the plan says of
`connects`. The error that the line itself has, such as the `PROC_CALL_FAILED` of a
waiter that failed, does not go to core.

A start that failed has no `proc.ended` of its own, and a process that goes after it was
given up gets no second one. Under `onFailure` core hears the
`proc.restarting` that follows it. If the instance stays off after it, core hears
the last end of the instance again with the error, or, if no start of it succeeded,
a `proc.ended` with `role`, `instance`, empty `lastLogLines` and the `error`, but no
`pid`. So under `never` a shell hears of a core that was given up once with
`PROC_NOT_ENDING`, and with `PROC_STAYS_OFF` when it has gone.

Each message is sent without waiting. One that cannot be sent is one warning
`session.notifyFailed`, with the role, instance, pid and `processStartTime` of the
child that was to hear it, `method`, `about` (the role and instance that it is
about), and `reason` (`noRoom` or `closed`), or `error` and its code. Such a message
is not sent again: a core that missed the `proc.ended` with an `error` of audio
hears it only when it becomes ready once more.

What core asks for. When the user wants the sound back, core asks with
`proc.startAgain {instance}` for one more start of an audio that stays off
([core.md](core.md#while-audio-is-away)). The answer is empty and comes once the start is
due; core hears of the process itself from `proc.started`. An audio that runs or is about
to start gets the same answer and no second process, because two windows can ask at once.
The errors:

- `PROC_NOT_ENDING` (`component`) after an end without a code, until the process has gone;
  under `onFailure` audio then starts again by itself;
- `IPC_TIMEOUT` (component guardian, timeout_ms 0) once the end of the program has begun;
- `IPC_FRAME_MALFORMED` for an instance that the plan does not have in the role `audio`.
  The user starts the shell again in the report window, which knows its state.

Every other role gets -32601.

What audio hears. The first request on every link to a child in the role `audio` is
`transport.stopAll`, with the count of the Stops that the user has asked for in the report
window of this run. Audio lets core in only after it. Each further Stop is one more such
request, and the loop goes on without its answer:
[report-window.md](report-window.md#stop) has the whole way. One that cannot be sent is a
`session.notifyFailed` without `about`. A Stop that no audio process has taken goes to core, as the
same request, and the loop does not wait for that answer either.

What the user hears of the interface (ADR-0002 item 3). The interface is the first shell
of the plan. After each event and each look the loop finds out from what it knows what
there is to say about it (`src/interface.rs`), and the report process says it:
[report-window.md](report-window.md) has the states, the messages and the window. Two
times count:

- A start is slow after 10 s, and the first one counts from the start of the guardian. So
  the time until the turn of the shell counts, and the creation of its process, in which
  Windows can read the whole program from a slow drive.
- An open window hangs once the shell has been silent for 10 s, counted in looks as for
  the watch, but without its patience for a process that computes. That is a message and
  nothing else: only the watch ends a shell, after its own limit. A shell that the watch
  does not know, because its plan entry says that it does not connect, has this report
  too if it beats.

The report process is `UtaiEditor.exe --report`, with the role and the instance `report`,
which no plan can give to a child of its own. It is no part of the plan: core hears
nothing of it, and the loop does not go on for it alone. It is started when there is
something to say for the first time, stays for the rest of the run, and is watched and
started again as a child with `onFailure`; the next one shows what the last one did. It has
10 s to become ready once it is loaded. If it stays off, each new state starts it once more,
but nothing sets its counts back. One that was given up may still have its window on the
screen, and no lock keeps a second window out. So no state starts another process beside
it, and the user never sees two reports. When it has gone, the next one starts and shows
what there is to say then, or nothing if the interface is back. A state that cannot be
sent to it is sent again with each turn of the loop, and `session.notifyFailed` says so
once for each.

A report that stays until the user answers holds the loop, also when nothing of the plan
runs any more. If nobody shows such a report, nobody can say that the interface does not
come back, and core and audio would go on without any window. So the guardian begins the
end of the program once the report process stays off for good, or once it has not been told
of the state for 30 s (`REPORT_WAIT`), counted in looks: Windows may not have created it,
or it never answers, or it was given up and has not gone. The time in which Windows loads
it does not count, because that has a limit of its own.

If the last process of the interface was given up and has not gone, the interface can still
come back by itself. So the guardian then waits four times as long, also if the report
process stays off. Once the old process has gone, the time begins anew. A report that goes
by itself, because the interface is being started, ends nothing. A guardian that somebody
started with standard streams has no report process, `report.notShown` (info) says so once,
and it goes on without one.

The end of the program (ADR-0002 item 3a) begins with the goodbye of a shell, its
`session.done`, whatever the shell does after it. An end of a shell without a goodbye is
an end like that of every other child. But while Windows signs the user out or shuts down
(`SM_SHUTTINGDOWN`), it ends the processes itself, and the end of any
child then begins the end of the program too. It also begins with an exit in
the report window. `quit.begun` (info) says it once, with the `source`: `shell` for the
goodbye, `sessionEnd` for the sign-out, `report` for the exit in the report window, and
`noWindow` if neither the interface nor a report can be there any more.

From then on nothing is started. A restart that waits does not come, no line says of an
instance that it is started again or stays off, no silence is judged, and no report comes
up. Then:

- Core and audio get `session.shutdown` at the same time, with the reason `userQuit` and
  4000 ms (`END_DEADLINE_MS`). If core went first, audio would play on for some seconds.
  One that becomes ready later gets it then. Core confirms the changes that it has taken
  before it ends ([core.md](core.md)), and audio cancels its exports and leaves no
  unfinished file. If the message cannot be sent, that is a `session.notifyFailed`
  without `about`.
- The guardian waits until core and audio have ended, for 6 s at most (`END_WAIT`), and a
  shell that said goodbye, for 15 s at most (`SHELL_WAIT`). It says that before its
  window goes, so a web engine that stands still cannot keep the program alive for longer.
  The main process of shell B is its web engine: half of its ends took less than 2 s, but
  one of 28 took 7 s. On a machine whose processors were all busy five ends took 6 to
  16 s, and for the last 1 to 7 s of that Windows was taking the process down already. What
  still runs after its time is ended by the guardian, with the code 1 and after a
  `proc.overdue` (warn) with the fields of the child. A process that Windows takes down
  already cannot be ended once more, and that is no failure.
- A report that is on the screen says meanwhile that the program ends. The report process
  gets the same `session.shutdown` once all the others have ended, or at once if its
  window is not there, and has 6 s from then on. If the last of the others was overdue,
  the guardian waits for nobody any more, and the report process ends abruptly.
- If the shell exited with 0, the guardian also waits until the processes of its web
  engine are gone, for 15 s at most from the exit of the shell (`ENGINE_WAIT`), and looks
  every 20 ms. `job.leftRunning` names those that still run after that. A window that one
  of them still has is no reason to wait longer. The guardian does not wait for them
  after another exit of the shell, nor when Windows signs the user out.

Then the guardian ends. These end abruptly: core, audio or a shell that is overdue; every
child that has no link to the guardian or plays another role, such as a worker; a web
engine after its 15 s; and a dump that is still being written. So does a shell that has not
said goodbye, together with its web engine: after an exit in the report window while the
interface hangs or its start is slow, both end as soon as core and audio have gone, and what
the pages stored last can be lost. Nobody asks the user before an export is cancelled.

At a sign-out, a restart and a shutdown Windows ends the processes of the user from high
levels to low (documented at `SetProcessShutdownParameters`) and promises no order between
those of one level. The guardian, core and audio set theirs at their start, right after
the start of crash capture (`shutdown` of `utai-crash`):

| Process | Level | Flag |
| --- | --- | --- |
| The shell | Our code sets none; the default is 0x280 | None |
| The report window | 0x280, the default | None |
| The guardian | 0x27E | `SHUTDOWN_NORETRY`: no dialog of Windows if it does not go |
| Core, audio | 0x27D | None |

So the interface is to go first, while the others are still there for its goodbye, and
then the guardian, whose job takes core and audio along. With one level for all, Windows
ended audio first, before any goodbye of the shell, at each of six sign-outs (measured on
Windows 10 and 11 with both shells). With the levels of the table the shell said goodbye
first at each of four sign-outs, one for each shell on Windows 10 and on Windows 11. The
guardian then asked core and audio to end, and no process stayed behind. Windows ended the
guardian itself before it was done: its log never came to `guardian.exiting`. It has the
clean end of core all four times and that of audio three times. Whether the web engine of a
shell sets a level of its own has not been measured. A child takes over neither the level
nor the flag of its parent, so a new process has the default until it has set its own.

`shutdown.level` in the logs of the guardian, the report process, core and audio says
what holds: `level`, `flags` and `osError`. If Windows refused the call, `osError` is its
error and the line is a warning. The process then goes on with the default.

A guardian that dies takes everything with it at once, because the job closes with it. Only
while Windows creates a process for it, that call keeps the process of the guardian and with
it the job. So the children run on until the call returns, which can take minutes with a slow
drive.

While the guardian only waits for a shell that was closed or for its web engine, nothing of
the program is to be seen, and the user can start it again at once. The second guardian
has another run id, so its pipes, its logs and its dump server have names of their own,
and what it tidies in the folders that both use belongs to no run that still lives. Its
core opens the journal as soon as the old core is gone. That one was told to end at the
goodbye and is ended 6 s later at the latest, but nothing holds a new core back until
then. What keeps two cores off one journal is `recovery/lock`, which a core holds as long
as it lives: another one waits for it for about a second, has no document then, and tries
again every 5 s ([core.md](core.md)). The old web engine can still hold its data folder;
the guardian does nothing about that, and the new shell has to deal with it.

When all planned children have ended, or the end of the program is over, the guardian
closes the dump server and the pipe server and then ends everything in the job, with the
code 1; it does not wait for that. Closing the job alone would not do: a thread that still
creates a process holds it open until Windows returns. The guardian does not wait for
such a thread either. It then writes `guardian.exiting` as the last line of its log and
exits 0, or 1 if a child waiter failed. A guardian that fails before its first child
writes `guardian.failed` if its log is open, says so in a window where somebody can see
it ([report-window.md](report-window.md#a-guardian-that-could-not-start)), and
exits 1 without that line.

After `guardian.exiting` the process of the guardian is gone at once, unless Windows still
creates a process for it. Then it stays until that call returns, which can take minutes
with a slow drive. Nothing else of the program runs meanwhile, and UtaiEditor can be
started again.

The pipe exists before spawning. Hello admission requires the pipe client PID
to match the hello PID, a still-running held child process with that PID and
creation FILETIME, and matching role and instance. Refusals use
`GUARDIAN_PEER_REFUSED`. Diagnostics additionally allow outside clients of role
`test` with their actual pipe client PID, without opening them or checking their
job membership. Admission never looks up a child solely by PID.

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
Counts are final only after the connection ended and was closed. Refused peers
and handshakes that never reached Ready have no line. A strong registry keeps
links until their reports are written, including links not yet dispatched.

`link.stats` is the only sign that a link's counts were written, except that
`guardian.exiting` follows the counts of all the guardian's links.
`core.audioDown`, `core.sessionEnded`, `audio.sessionEnded` and `proc.ended`
can precede `link.stats`. When ending processes in order, wait in the
surviving process's log for the `link.stats` with the ended peer's `peerPid`
before ending that process. Read the guardian log to its end only after the
guardian process has exited. A process terminated from outside writes nothing;
the surviving end reports that link.

Diagnostics require both the `utai-guardian` feature `diag` and `UTAI_DIAG=1` at
start. `diag.jobMembers {}` queries the guardian's own job, then opens each
listed process once with `PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE`
for creation time, image name, private bytes, a zero-time exit check and both
membership checks. `JobMembers` contains `members` and `skipped`. Each member
has pid, `processStartTime`, `inOurJob`, `inAnyJob`, optional `imageName` and
`privateBytes`, and `errors`. `imageName` is only the last path component from
`QueryFullProcessImageNameW`; the folder never leaves that query function.
`privateBytes` is `PrivateUsage` from `K32GetProcessMemoryInfo`, not working set.
Both queries use that same handle, before the exit check. A failed query leaves
its value absent and adds an `ErrorObject` naming the call and numeric OS error;
otherwise `errors` is empty. Exited entries are omitted as before.
Open failures other than an already-gone PID, and creation-time query failures,
produce a `skipped` entry with pid and `error`, plus the existing
`job.memberSkipped` warning. `skipped` is empty for a complete successful query.
Processes outside the guardian's job never appear in the answer, so the two
membership flags cannot reveal a process that escaped. Nested-job members are
included in the outer job's list. While the dump of a child that hangs is being
written, the list has one process more: the clone of that child, with its image
name.
`diag.kill` requires `pid` and decimal FILETIME `processStartTime`, and takes an
optional decimal or `0x` hexadecimal 32-bit `exitCode`. Without it the process
ends with `diagKillDefaultExitCode` (1), an `errorExit`. Direct
children use their retained handles; other members are opened once, checked and
terminated through that same handle. Outside, mismatched and invalid-code
targets get the corresponding `DIAG_*` error. An `exitCode` of another JSON type
is rejected by IPC with -32602, except null, which counts as absent as in every
optional field.
`diag.inject {fault}` makes the guardian itself crash, with `accessViolation` or
`fastFail` (a failed stack check, 0xC0000409). It writes `diag.injected` with the
fault, answers `armed`, and crashes 100 ms later on a thread of its own, so that
the answer can leave. A client on a busy machine can still see the link end
before the answer. Neither fault leaves a dump or a `guardian.exiting`, and the
job that closes with the guardian ends every child. Any other fault is rejected
with -32602. The guardian sets the error mode that forbids error reports
(ADR-0027) before anything else, but Windows takes it away for some milliseconds
of each dump ([crash-capture.md](crash-capture.md#limits)). So a test asks for a
fault only while the guardian writes no dump.
With diagnostics off, every request but the `proc.startAgain` of core and the
`shell.windowsBefore` of a shell receives -32601, and outside test clients are refused. RPC
application errors include the English detail and an `ErrorObject` in their data.

Events are `link.stats`, `guardian.started`, `guardian.exiting`, `guardian.failed`,
`guardian.panic`, `crash.capture`, `shutdown.level`, `logs.swept`, `diag.injected`, `proc.started`, `proc.ready`,
`proc.readyTimeout`, `proc.creationDelayed`, `proc.startFailed`, `proc.loading`, `proc.unwatched`, `proc.hang`,
`proc.recovered`, `proc.notEnding`, `proc.ended`, `proc.gone`, `proc.restarting`,
`proc.notRestarted`, `proc.startAgain`, `quit.begun`, `proc.overdue`, `proc.errorModeRepaired`,
`proc.errorModeFailed`, `listener.acceptFailed`, `session.refused`,
`session.ended`, `session.replyFailed`, `session.notifyFailed`, `session.heartbeatInvalid`,
`session.reported`, `session.windowsIgnored`, `session.beats`, `job.memberSkipped`, `job.memberEnded`,
`job.leftRunning`, `job.notEmpty`, `shell.runtimeAccess`, `shell.toTheFront`, those of
the dump server, `report.notShown`, `report.pressIgnored`, `stop.asked`, `stop.answered`,
`stop.unanswered` and `stop.passedOn`, and `report.shown` and `report.failed` of a
guardian that could not start ([report-window.md](report-window.md#events)). The two
events of the error mode can be about any process of the job, and
[crash-capture.md](crash-capture.md#the-error-mode-of-the-whole-job) has their
fields. The other process events (`proc.*`) contain role,
instance, PID and `processStartTime`; start failures instead contain role,
instance, call and OS error, and `proc.creationDelayed`, `proc.restarting`, `proc.notRestarted` and
`proc.startAgain`, which are about an instance and not one of its processes,
role, instance and their own fields. End events add `exitCode`, `exitCodeName`,
`stdioLogPath` and `lastLogLines`, optional `endClass`, `dumpPath` and
`noDumpReason` ([crash-capture.md](crash-capture.md#the-record)), and
`longestSilenceMs` for a child that was watched.
Start failures use `PROC_START_FAILED`; other supervision calls use
`PROC_CALL_FAILED`. A process waiter reads the actual handle's exit code, then
shares a two-second deadline between output draining and consuming session Ended.
No waiter relies on pipe EOF: grandchildren can keep the streams open.
A waiter failure still makes the loop write `proc.ended` with the known identity,
available exit facts and error code, and makes the guardian exit nonzero after
the plan.
Failed reply sends are `session.replyFailed` warnings with the method and request id. Session event
threads always send with `SendWait::NoWait`. Finished sessions release their
connections after their link reports, and the listener joins finished session
threads between accept attempts. After the last child has ended, the main thread
closes registered links and writes any missing reports; the server joins all
session threads before `guardian.exiting`.

Listener accept errors are logged as `listener.acceptFailed` with their code. A
failure that repeats is logged when it starts and then once a minute with a
`repeats` count; repeats counted after the last line are not reported when the
run ends or its code changes. The listener tries again after a delay that
starts at 50 ms, doubles up to two seconds and returns to 50 ms after an accept
attempt that does not fail. Existing sessions and the launch plan continue. Failed
guardian log writes are reported on stderr once per guardian, and the next line
that is written counts them in `lost` ([logs.md](logs.md#a-line)); the plan and
its children continue. These failure policies are candidates.
Refused hellos produce `session.refused` at warn with role, instance, PID and
`GUARDIAN_PEER_REFUSED` (candidate). A session end carrying an error is logged
as `session.ended` at debug. The guardian hello reports the system's actual
`QueryPerformanceFrequency` value.

Exit text is eight uppercase hex digits after `0x`. Known NTSTATUS values,
`MSVC_CPP_EXCEPTION`, `CHROMIUM_OUT_OF_MEMORY`, `CRASHPAD_CRASH_NO_DUMP`, `CRASHPAD_SNAPSHOT_FAILED`,
`RUST_PANIC_EXIT` (101) and the three reserved protocol exits have
symbolic names; others have name `unknown`. The classes are those of ADR-0028
item 1, and the first one that fits counts. `hang` is an end with 0x20550010 of a
child that the guardian ended because it hung (above). Code zero is `cleanExit`
with `session.done` and `silentExit` without it. `nativeCrash` is one of these
codes, and any end with a code after the crash callback asked for a dump, unless
the server refused the request as that of another process:

- an error code of Windows itself (0xC0000000 to 0xC000FFFF), except Ctrl+C
  (0xC000013A), a debugger that ended (0xC0000354, `STATUS_DEBUGGER_INACTIVE`)
  and an end while the process was being started (0xC000010A,
  `STATUS_PROCESS_IS_TERMINATING`);
- a wrong alignment, a breakpoint or a single step (0x80000002 to 0x80000004);
- the exception of C++ (0xE06D7363), of its loader for late DLLs (0xC06D0000 to
  0xC06DFFFF), of .NET (0xE0434352) or of Chromium without memory (0xE0000008);
- the end with which Crashpad, the crash reporter of a web engine, follows a crash
  that it could not write: its handler did not answer (0xFFFF7001), could not
  take its snapshot (0xFFFF7002) or was not connected (0xFFFF7003);
- 101, a Rust panic that ended the program.

Every other code is `errorExit`:

| Exit code | Who ends like this |
| --- | --- |
| 1 | `diag.kill` without a code, and the Task Manager |
| Any other small number | A program that gave up |
| 0x20550001, 0x20550002 | A shell that could not start (`shellPinRefusedExit`, `shellRuntimeMissingExit`) |
| 0x20550010 | A process that the guardian ended because the dump of its panic took too long (`hangTerminatedExit`); the same code after a hang is `hang` |
| 0xC000013A, 0xC0000354, 0xC000010A | A program that Ctrl+C ended, whose debugger ended, or that was ended while it was being started |
| Any other large number | A program that ends with a number or an exception of its own, such as -1 |

An end without a code, because the guardian could not read it or no longer waits
for the process, has no class, also that of a process that crashed. `pythonError`
is not inferred.

`test-child <mode> [options]` supports these contract mode names:

| Mode | Effect |
| --- | --- |
| `accessViolation`, `stackOverflow [--thread]`, `heapCorruption`, `fastFail [--code <n>]`, `abort`, `purecall`, `cppException [--rethrow\|--thread]` | Print `trigger <thread id> <trigger>` and crash. [crash-capture.md](crash-capture.md) tells what each one is and how it ends. `--thread` crashes on a second thread, as native code starts them. `--code` is the code of the fast-fail, by default 2 (a failed stack check). `--no-client` crashes without the crash client. |
| `missingDll` | Not a mode of `test-child` but the program `test-missing-dll`, which Windows cannot start. |
| `busyLoop`, `holdLock` | Connect like `connect` and send one heartbeat. Then the main thread prints `trigger <thread id> <mode>` and never comes back: it computes, or it holds the loader lock and waits. The other threads run on. |
| `longNativeCall <ms>` | The same, with the line `trigger <thread id> longNativeCall <ms>`, but the main thread waits in one call of Windows for that time and then goes on like `connect`. Takes the options of `connect`; the timers run during the call. |
| `floodStdout <bytes>` | Write lines and a final `floodStdout done <bytes>` line. |
| `spawnGrandchild` | Print `console-window none` or `console-window present`, start an inherited-output, windowless `idle` grandchild (which also prints its console line), then print `grandchild <pid> <creation time>`. |
| `clockWriter --kind <kind> --section <name>`, `clockWriter --kind <kind> --run <run id>` | Write clock records into a named section that it creates, or into words of its own that it serves on the clock pipe of the run. Print `ready` with the name or the run id after the first record, and remain alive. The kinds and the other options are below. |

These additional modes are test-only and are not added to the contract:

| Mode | Effect |
| --- | --- |
| `invalidParameter`, `rustAbort`, `panic` | Crash like the triggers above, with `--no-client` as well. `rustAbort` is `std::process::abort`. |
| `requestDump` | Ask the dump server of `UTAI_CRASH_SOCKET` for a dump without crashing, print `trigger <thread id> requestDump` and then `dump <outcome>` for each request, and exit zero. Without a server exit 1. |
| `requestDump --trigger crashHandler\|panicHook`, `--pid <n>`, `--start <FILETIME>` | What the announcement says; by default `panicHook` and the truth about the process. |
| `requestDump --count <n>`, `--silent`, `--exit-after-ms <n>`, `--exit <n>` | Ask that many times, leave the announcement out, stay for that time after the last request, exit with that code. |
| `connect` | Validate environment and pipe spelling, retry a missing name up to ten seconds, handshake and send heartbeats. Print `heard <method> <params>` for each notification or request that comes, with the parameters as JSON, such as those that a child in the role `core` hears. Without a command nothing answers a request. After `session.shutdown` do the same as with `--done-after-ms 0`. |
| `connect --after <file>` | Connect only once this file is there, however long that takes. |
| `connect --ask-job-members` | Ask once, print the result and only then start the timers. |
| `connect --ask-inject-after-ms <n>` | After that time ask for the access violation of `diag.inject` and print the result. It ends the guardian and with it every other child. |
| `connect --done-after-ms <n>` | Send done, drain the connection for at least one second, then exit zero. |
| `connect --exit-after-ms <n>` | Exit zero without done. Options combine. Without timers, wait for pipe closure. |
| `connect --exit-code <n>` | Exit with this decimal or `0x` hexadecimal code instead of zero after done or the exit timer. |
| `connect --flood <bytes>` | After the handshake, write lines as `floodStdout` does, and only then start the timers. |
| `connect --commands <file>` | Do what the lines of this file say, below. |
| `exitCode <n>` | Exit with a decimal or `0x` hexadecimal code. |
| `failFirst <count> <code> <mode> [options]` | Count this start by creating `starts.<k>` exclusively in `temp` of `UTAI_DATA_ROOT`, from 1 on, and print `start <k>`. In the first `count` starts exit with the code at once, without a crash client; in every later one do what the mode says. Without `UTAI_DATA_ROOT` exit 2. |
| `holdFile <file>` | Hold this file, which must be there, with an oplock: whoever opens it next waits, as for a slow disk. A program that needs it as a library so waits in the loader of Windows. Print `holds`, then `wanted` once somebody waits, and remain alive. The end of the process lets the other one go on. |
| `idle` | Report console presence on stdout and `idle ready` on stderr, then remain alive. |
| `idle --exit-after-ms <n>` | The same, but exit zero after that time. Unlike `connect` it does not notice the end of the guardian. |
| `spawnNestedGrandchild` | Like `spawnGrandchild`, but assign the grandchild to the parent's own non-inheritable kill-on-close job, nested inside the guardian job. Check membership before printing the same identity line. A job-call failure prints its call and error number on stderr and exits 1. |
| `breakaway` | Query its innermost job and print `job-limits 0x<8 uppercase hex digits>`, attempt breakaway, print refusal or success, then end a successfully started child through its handle. |
| `printEnv` | Print sorted environment entries and exit. Tests supply an environment without account or machine data. |
| `printLines <text>...` | Print each argument as a line on stdout and exit. |
| `zeroWrite` | Call `WriteFile` directly on stdout with zero bytes, write at least 70000 bytes in lines, print `zeroWrite done` last, and exit zero. |

A child of the guardian gets no input, so a test that tells one what to do while
it runs adds lines to the file of `--commands`. A relative path starts at the
app root. The file may be missing at first. The child looks for a new whole line
every 20 ms and prints `command <line>` when it has taken one. An unknown command,
or a file that got shorter, ends it as `runtime-failed`.

| Command | Effect |
| --- | --- |
| `silent` | Send no more heartbeats. |
| `beat` | Send a heartbeat now and one each second from then on. |
| `busy <ms>` | Send a heartbeat whose `busy` announces a step of this length, and none after it. |
| `ready` | Send `shell.ready`, as a shell does when its main window is on the screen. |
| `windows <JSON>` | Send `shell.windows` with these parameters, as a shell does. |
| `ask-windows` | Ask for `shell.windowsBefore` and print `windows-before <JSON>`. |
| `start <mode> [<argument>]` | Start `test-third-party` in this mode and print `started <pid>`. It goes on when `test-child` ends. The rest of the line is one argument. |
| `press <JSON>` | Send `report.pressed` with these parameters, as the report process does when the user presses a button. |
| `answer <JSON>` | Answer the last request that came with this result of `transport.stopAll`, as the audio process does. Without a request it ends as `runtime-failed`. |
| `startAgain <instance>` | Send `proc.startAgain` for this instance, as core does, and print `start-again ok` or `start-again error <code> <name>`. |
| `goodbye` | Send done and go on, like a shell whose end hangs. |
| `done` | Send done and exit zero, like `--done-after-ms`. |

`test-third-party` of the same package stands in for a program that is not ours,
such as a resampler or a process of a web engine. It has neither a crash client
nor a link to the guardian, and it sets no error mode except when it is told to.

| Mode | Effect |
| --- | --- |
| `idle` | Remain alive. |
| `exit <n>` | Exit with this decimal code. |
| `clearMode [0x<mode>]` | Take `SEM_NOGPFAULTERRORBOX` out of its error mode, or set this mode, and print `error-mode 0x<mode>`. Print the mode again when somebody else has changed it. Then do both once more and remain alive. |
| `refuse` | Give its process object an empty access list, so that nobody can open it any more, the guardian neither, print `refuse <pid>` and remain alive. A handle from before keeps its rights, and the job still ends it. |
| `hold <file>` | Open this file, which is made if it is missing, so that no other process can open it. Print `holds <pid>` and remain alive, or print `held-by-another <OS error>` and exit zero. |
| `tree <depth> [<mode>]` | Print `tree <depth> <pid>` and start the same with a depth of one less, down to 0. The last process does what the mode says, and all others remain alive. Only a job ends the whole tree. |

In every mode of `test-child` without `--no-client` the crash client writes its
events to stderr, one line each with the name and the fields as JSON:
`crash.capture` only when something that was asked for is missing, such as a dump
server that does not answer, and `test.panic` and `crash.panicDump` for a panic.

In both programs every unknown mode, missing mode and bad argument exits 2;
command-line errors are printed on stderr. A trigger that does not end the
process exits 1 and says so on stderr. Connect's results are below; the
exit-0 and exit-2 cases print nothing about themselves on stdout:

| Printed line or condition | Exit |
| --- | --- |
| Successful done, exit timer, or pipe closure after Ready | 0 |
| `refused <code>`, only for `EndReason::Refused` | 1 |
| Invalid or missing connect environment, including the guardian pipe spelling | 2 |
| `handshake-failed <code>`, for other connection or handshake failures | 3 |
| `runtime-failed <detail>`, including request timeout, undecodable reply, or send queue `NoRoom` | 3 |
| `ask-job-members ok` or `ask-job-members error <JSON-RPC code> <error code>`, and the same with `ask-inject` | Continue to timers and heartbeats |

These requests use `SendWait::NoWait` from the event thread. A closed
pipe during a heartbeat or done send waits for `Ended` and exits zero.

The kinds of `clockWriter`. The pattern of a record is `clock_pattern::record(k)`, in
which every field depends on the number `k` of the record, also `epoch`. The function
is public, doc-hidden and built unconditionally, and the IPC stress tests use it too.

| Kind | What it writes |
| --- | --- |
| `static` | The record of the clock vectors, once. It has the number 42, because 41 records are prepared and discarded before it. |
| `sequence` | The pattern, at full speed. |
| `paced` | Every 10 ms a playing record whose anchor is now, at 48,000 frames a second. Frame 0 is at the counter that it prints before `ready`: `paced <start counter> <counter frequency> <rate>`. The anchor frame is the nearest whole one. |
| `early` | The pattern at full speed, but with both sequence numbers stored before the payload. A reader finds records with a wrong checksum, and records that pass every check with the fields of the one before. |
| `mixed` | The pattern at full speed, but with the `anchorTimelineFrame` of the record before, under a right checksum. |

`early` and `mixed` are controls: a check that calls them good checks nothing.
`--epoch <n>` sets the epoch of `static` and `paced`, which is 7 and 1 without it.
`--notify-ms <n>`, only with `--run`, tells the pipe about a record at most once in this
time; with 0, the default, it does so after each record.

With `--run` the pipe is `utai-<run id>-audio-clock`. Only clock frames are on it, from
the test child to its client. Every process of the same user on this machine may
connect, one is served at a time, and there is no hello
([protocol.md](protocol.md), `ClockFeed`). The writer then also reads its standard
input. Each line is the decimal value of a handle that somebody has made for this
process, to a section of at least 256 bytes. The writer maps the section, closes the
handle, and from then on writes each record into the bytes 128 to 255 too, with
numbers of their own that go on from the one that it finds there. It prints `mapped`
after its first record there, or `refused <Win32 number>`, which is 5 for a handle
without write access. A later section takes the place of the one before. A line that is
no number ends the writer with exit code 1; the end of the input changes nothing. A
child of the guardian has no standard input, so whoever wants to hand over a section
starts the test child itself.

Guardian tests find `test-child.exe`, `test-missing-dll.exe` and
`test-third-party.exe` beside `CARGO_BIN_EXE_UtaiEditor`. Supervisor tests find the profile folder above their
test executable. The pinned Cargo can put tests under
`build/<package>/<hash>/out`, so the lookup recognizes both layouts and checks
only the profile folder. Missing executables fail with
`cargo build -p utai-test-child`. Select `-p utai-test-child` with guardian tests
so that Cargo builds all of them before execution, including in an empty target folder.
Tests use separate marked app roots, held process guards, bounded waits and
watchdogs that terminate only their own processes. Successful roots are removed;
failed roots remain for inspection. Heavy tests share a poison-tolerant mutex.
The names of the roots have five characters, so that the path of the socket in
them fits when the folder for temporary files has a path of up to 75 bytes.

The fields of a log line, the names of the files, the data values as raw UTF-8, the separate stdio files, the chain of
the first file and the last three, and the retention of 30 days and 256 MiB are settled by ADR-0013 items 17a to 17d
([logs.md](logs.md)). All the following are candidates, not settled policy:

| Choice implemented | What settles it |
| --- | --- |
| Rotation at `LOG_ROTATION_BYTES`, currently 16 MiB | Logging measurements. |
| Direct `CreateProcessW` with an explicit handle list | Stable std support for handle lists and concurrent-start measurements. |
| Child current directory is the app root | Packaged component startup measurements; later. |
| Combined last 20 output lines, the time of reading and `out ` / `err ` in front of each | Diagnostic readability and stream-drain measurements. |
| 8 KiB retained bytes plus ` [cut]`; invalid UTF-8 replaced and marked ` [invalid utf-8]` | Output stress and diagnostic readability measurements. |
| Listener accept failures log their code, wait 50 ms and retry without ending sessions or the plan; guardian log failures report once on stderr and continue | Failure-injection and operational logging review; later. |
| Refused hello uses warn `session.refused` with role, instance, PID and `GUARDIAN_PEER_REFUSED` | Session diagnostics and log consumer review; later. |
| Two seconds shared by stream EOF and session Ended consumption | Delayed final-message and inherited-pipe measurements. |
| Eight uppercase exit hex digits, listed names, `unknown` fallback | Shell log interoperability and the exit-decoding decision. |
| Clean, silent, native and error classification from the code, `hang` from the end by the guardian; no `pythonError` yet | Crash drills and the first Python worker. |
| `proc.notRestarted` only under `onFailure`, `clean` at info; a restart has no `proc.readyTimeout` | What core and the pages need of these lines. |
| Core hears the last word about each instance at its readiness; no `error` after a clean exit, and one after every other end or failed start after which the instance stays off; no `pid` if no start of it succeeded | What core and the pages need of these messages (ADR-0013 item 25b). |
| Test-only mode set and names | Supervision test requirements; later contract review if needed. |
| Strict JSON plan, instance constraints, defaults | Packaged launch-plan decision and filename portability tests. |
| Spawned/InJob/Running/Ready/Ended lifecycle, readiness at the handshake and for a shell at `shell.ready` | Restart measurements of the shell; later. |
| 5 s for the processes that a shell left running; every end below a shell at info before `shell.ready`, and after it only one with a code that is not 0 | Restart measurements of the shell, and the logs of real starts; later. |
| Start failure logs and continues; timeout advances without terminating | Component startup/failure measurements; later. |
| Event names and output filenames use instance instead of role | Log consumer integration, including repeated roles. |
| Compile-time feature plus runtime opt-in for diagnostics | Diagnostic availability/release review; later. |
| The limits, error codes and events of the dump server | Crash drills. |
| The limits of a silence, 50 ms and three limits as the marks of processor time | `longestSilenceMs` of long sessions on slow and loaded machines. |
| 120 s for the loader, and its line after 10 s | `elapsedMs` of `proc.loading` and the time until `proc.ready` on slow disks. |

Additional implementation choices: instance uniqueness ignores ASCII case because
Windows filenames do; plans cannot set hidden drive entries or NUL-containing
strings; equal connect timers send done; embedded carriage returns in captured output become `\r`, and a final
unterminated line is retained. The CR in a CRLF ending does not count against the
8 KiB line limit. Successful zero-byte anonymous-pipe reads mean a zero-length
write; drains continue until the OS reports broken pipe or handle EOF.
Files use exclusive creation to avoid truncation.
