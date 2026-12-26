# Core, document and export tasks

`utai-core.exe` is a windowless process. It owns the document, the task table
and pending audio requests on one dispatcher thread. Connection threads
deliver ordered events through a bounded channel; every dispatcher send uses
`SendWait::NoWait`. A thread of its own reads and writes the command journal, in
which the document outlives core ("The document at work" below). Core loads no
decoder, audio device or ML runtime.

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

`link.stats` is the only sign that a link's counts were written.
`core.audioDown`, `core.sessionEnded`, `audio.sessionEnded` and `proc.ended`
can precede it. When ending processes in order, wait in the
surviving process's log for the `link.stats` with the ended peer's `peerPid`
before ending that process. Read the guardian log to its end only after the
guardian process has exited. A process terminated from outside writes nothing,
nor does core when a panic ends it (`core.panic`); the surviving end reports
that link.

## Environment and lifetime

Core reads only its environment, with no command-line options:

| Variable | Check |
| --- | --- |
| `UTAI_RUN_ID` | Exactly 32 lowercase hexadecimal digits, parsed by `RunId`. |
| `UTAI_ROLE` | `core`. |
| `UTAI_INSTANCE` | 1-32 ASCII letters, digits, underscores or hyphens. |
| `UTAI_PIPE_GUARDIAN`, `UTAI_PIPE_CORE`, `UTAI_PIPE_AUDIO` | Protocol pipe prefix, run id, hyphen and corresponding suffix, exactly. |
| `UTAI_APP_ROOT` | Absolute folder path; never created. The settings lie below it. |
| `UTAI_DATA_ROOT` | Absolute folder path; never created. Core creates only `recovery/` below it, for the command journal and the records of exports. |
| `UTAI_LOG_DIR` | Absolute folder path; created if missing. |
| `UTAI_DIAG` | `1` enables diagnostics only with the Cargo feature `diag`. |
| `UTAI_CRASH_SOCKET` | Optional: the guardian's dump server ([crash-capture.md](crash-capture.md)). Core runs without it. |

Missing or invalid configuration produces one English stderr line naming the
variable and exits 1. Core writes nothing to stdout. Exit 0 follows shutdown;
configuration, startup or guardian-link failure exits 1; a panic logs
`core.panic`, asks for a dump and exits 101, also when a shutdown or the loss
of the guardian ends core's work meanwhile; `core.exiting` is then not logged.

The first statement of `main` starts crash capture, and the second one sets the
level at which Windows ends core at a sign-out ([guardian.md](guardian.md)).
Startup then reads the
configuration, opens the rolling log, writes `core.started`,
`crash.capture` and `shutdown.level`, creates the core listener and connects to the
guardian. The listener therefore exists before the
guardian sees core Ready. Core's hello reports its actual PID, process creation
FILETIME and QPC frequency, protocol version constants, no capabilities,
`MAX_MESSAGE_BYTES`, and build id `utai-core`. After Ready it verifies the
guardian role. Only then does it open the journal, accept sessions, connect to
audio and send the initial heartbeat. The dispatcher sends increasing heartbeat
sequences from 1 at `HEARTBEAT_INTERVAL_MS`; neither the journal nor audio delays
readiness.
A heartbeat with `NoRoom` is skipped. Any other send error logs
`core.forwardFailed {component: guardian, reason}` and exits 1, just as Ended does.
The guardian reports core as a process that hangs when no heartbeat comes for
`heartbeatTimeoutMs` ([guardian.md](guardian.md)). So a turn of the dispatcher that
can take more than one second on a machine without load moves to another thread, or
a heartbeat before it announces it with `busy`.
Pump, accept, audio-link, log, journal and export threads use fallible thread creation. A failed
pump closes its connection and returns any admission place, with a failure log;
failed startup threads exit 1. Shutdown falls back to closing on the calling
thread if a parallel close thread cannot start.

With `session.shutdown` core stops acceptance, and says nothing more to the windows about
audio, which ends too. `doc.apply`, `doc.newTestProject`,
`export.start` and a Play get `IPC_TIMEOUT` (component core, timeout_ms 0) from then on,
and so does every request that still waits for audio or for the opening of the
journal, for which core does not wait, or for the record of its export. The changes that core
has taken before are still recorded and answered, and so is a new document that is on its way;
heartbeats and other requests go on meanwhile. When no change waits any more, the journal
thread gets its last job, `End` ("The thread" below). If audio is described, core sends it a
`stop` at once, because audio lives on without core
([audio.md](audio.md#sessions-and-shutdown)), and cancels the running exports. It waits until
they have ended and the disk has what the next core has to know of them ("Records of exports"
below).

After half of the deadline core waits no longer for the disk or for audio, and logs
`core.journalNotDone` if a change or the job `End` has no answer. What has no answer then may
be in the journal or not, and the new document may be there or not, which is also all that the
sender knows of it. An export that has not ended has its record, so the next core tells how it
ended.

Core then drains audio for at most 500 ms or a third of the remaining deadline, and closes all
session connections in parallel under one shared drain of at most one second or half the
remaining deadline. It then sends `session.done`, drains the guardian for at most one second or
the remaining deadline, and exits.
Each of these two drains gets at least 200 ms, also when the deadline is over:
the guardian counts an end without `session.done` as a failure. Core can
therefore end up to 400 ms after the deadline when a peer does not read.
A guardian disconnect without shutdown exits 1. Guardian requests, including
`app.prepareQuit`, receive method-not-found.

The guardian tells core what becomes of the other processes: `proc.started`,
`proc.ended` and `proc.restarting`, and when core becomes ready the last of them
about each other instance ([guardian.md](guardian.md), "What core hears"). Core
logs each under its method name with its parameters as fields: at info, and an
end with an `error` at warn with the code of that error. Such an end means that
the instance stays off until UtaiEditor starts again, or until the user asks for
another start, of the shell in the report window and of audio in a window
(`engine.startAgain` below): `PROC_STAYS_OFF`, `PROC_START_FAILED`,
`PROC_RESTART_BUDGET_SPENT` or `PROC_NEVER_READY`. With `PROC_NOT_ENDING` it stays off
until its old process has gone, and then core hears what comes next. It has no `pid` if no start of the
instance succeeded.
For audio core keeps that error until the guardian has agreed to such a start or tells of
one, and looks for no audio link meanwhile; a link that it still has, for example to a process
that the guardian gave up because it did not end, it closes. A clean exit of audio, for
which the guardian has no error, is the same with `PROC_STAYS_OFF`, because the guardian
starts nothing by itself after one.
What the windows hear then is in "While audio is away" below. An end of the audio process
that had the last link, or any end after which audio stays off, is also the end of the
exports in it ("Exports" below).

What a page can show of this today: the product page (`ui/src/App.tsx`) shows
nothing. The test page `ui/test-pages/slice/SlicePage.tsx` shows the code and the
English detail of a refused play, pause, stop or export as its last failure, and so the
error of an end after which audio stays off, and the same of an export that core
accepted and that then failed. A Play that was not taken (`accepted: false`) has a notice in the
language of the window, from `locales/<language>/playback.ftl`, until the next command. The
page shows what the shell says of its link to core
([protocol.md](protocol.md), "Relays"), the last `engine.status` and the last transport, and neither
of them while core is away. Its button "Start the sound again" is there only while the status has
`PROC_RESTART_BUDGET_SPENT`, `PROC_NEVER_READY`, `PROC_STAYS_OFF` or `AUDIO_LOAD_ENDED`, whose texts
for the user name it. The shells pass core's answers and notifications to the pages unchanged.

## Admission and methods

The core pipe accepts `shell` and `probe`, plus `test` when diagnostics are on.
The hello PID must equal the pipe client's PID. An atomic compare-and-swap
reserves one of 16 places during the hello check; the dispatcher releases it
only when it handles Ended. Other peers receive `CORE_PEER_REFUSED {role, pid}`.
Refusals drain on their own connection threads for up to one second. Job
membership checks and heartbeat deadlines for sessions come later.

Ready shell and test sessions receive `doc.changed`, `settings.changed`, `task.updated`,
`transport.stateChanged` and `engine.status` in production order. Probe sessions
receive none. The session that connects first and every session that connects
after it receive the current engine status, and then the transport as the other windows
see it, once any audio has told core of one. Then comes `doc.changed` with `refetch: true` and the
revision, 0 without a document, unless core is still at its first opening of the journal,
whose end every session hears. A send with no queue room is dropped and
counted, with at most one `core.fanoutDropped` line per session per minute. A reply refused by the sender
logs `core.forwardFailed` with its method and error, then attempts the same id
once with JSON-RPC -32603 carrying that error object. A reply that fails because
the session can no longer send is dropped without a line or a second attempt;
the session's end is logged as `core.sessionEnded` when its Ended event is
handled. Notification send errors log at most once per session per 60 seconds,
with a repeat count.

| Method | Behaviour |
| --- | --- |
| `doc.getSnapshot` | Revision and track ids/names, and `setAside` if there is something about the file that the user has to know ("The document at work" below). |
| `doc.getRange` | Checks reversed ticks, UUID syntax, then track existence; otherwise returns empty items. Errors are `DOC_COMMAND_INVALID {op}` or `DOC_TARGET_NOT_FOUND {target}`. |
| `doc.apply` | Applies one validated command and records it in the journal. Only then it answers revision and `committed: true`, broadcasts the resolved form and refreshes audio. `clientSeq` is logged only. |
| `doc.recover` | What the user chose while there is no document: `again` opens the journal once more, `before` begins with the document without its last changes, `new` with an empty one; both keep the old file. Answers the revision. While there is a document it gets -32602 and changes nothing. |
| `doc.newTestProject` | Diagnostics only; starts the journal anew with other content, then answers revision, broadcasts `refetch: true` and refreshes audio. |
| `transport.command` | Replaces the client's sequence with core's sequence and forwards to audio. Without audio a `stop` and a `pause` are accepted at once, and the rest waits for up to 5 s ("While audio is away" below). Beyond the forwarding cap or on `NoRoom`: `IPC_TIMEOUT` (component audio, timeout_ms 0). After 10 s: timeout_ms 10000. A Play gets an error if there is no document, if audio could not load it or can still have another one ("Taking audio over" below). |
| `engine.startAgain` | The user wants the sound back that stays off ("While audio is away" below). |
| `export.start` | Waits for the record of the changes before it, and for up to 5 s for audio, then validates audio, path and range, in that order. Gets the id of the export task once the export has its own record and audio has taken it, or an error ("Exports" below). |
| `task.cancel` | Cancels a running export. While audio is away, and for any other task, it answers `accepted: false`. |
| `task.list` | All running tasks and retained terminal tasks. |
| `settings.get`, `settings.set` | Read the settings or change one ("Settings" below). |
| `log.sources`, `log.read` | List the log folder or read one file on the log thread ("Reading the logs" below). |

The `doc.` methods and `export.start` need the document; "The document at work"
below says what they get while there is none.

Core relays only `transport.command` to audio for now, together with its own
load-project, export-run and task-cancel requests. Hardware,
audition, device, engine-counter and other requests receive
`envelope::unknown_request` (-32601, `IPC_METHOD_NOT_FOUND`, component `core`).
All session notifications, `audition.stop`, `preview.start` and `preview.stop`
among them, are accepted and ignored.

## Settings

The settings of the user are one JSON file, `config/settings.json` below
`UTAI_APP_ROOT`. Core alone writes it. It is UTF-8, indented and sorted by key,
so that a person can read and edit it, and has at most 256 KiB, so that an answer
with all of it fits into a message:

```json
{
  "format": 1,
  "values": {
    "ui.language": "ja"
  }
}
```

Core knows no key. Whoever uses a setting checks its type and takes its default
when it does not fit, because an edit by hand can write anything.

Core keeps no copy. `settings.get {key?}` reads the file and answers all values,
or the one with this key if it is there. `settings.set {key, value}` reads the
file, changes one key, writes the file and then answers. So an edit by hand counts
from the next request on, and no old copy is written back over it. The text of a
value that a request does not change is kept byte for byte. Keys and fields that
core does not know are kept too: an older version that runs after a newer one must
not delete the settings of the newer one. Not kept are the spaces and line breaks
around the values, a byte order mark at the start, and how a name was escaped:
`"a\/b"` becomes `"a/b"`, which is the same name. An answer has the value of each
number as a double and not its text, `1.5` for `1.50`; nothing writes an answer
back.

| `config/settings.json` | `settings.get` | `settings.set` |
| --- | --- | --- |
| absent | no values; nothing is created | creates folder and file |
| good | its values | writes, then answers |
| held or not permitted, or the app root is gone | `STORAGE_CANNOT_READ {path, os_error}` | the same; nothing is written |
| larger than 256 KiB | `STORAGE_CANNOT_READ` with OS error 223 | the same; nothing is written |
| bad | kept as `settings.json.corrupt-<n>`; no values, and `setAside` | the same, then writes a new file with this one key |
| bad, and cannot be renamed | `STORAGE_CANNOT_READ` with the error of the rename | the same; nothing is written |
| of a newer format | `STORAGE_FORMAT_NEWER {path, format}`; the file stays | the same |

- **Bad** is a file that is not a JSON object, comments included; whose `format` is
  missing or not an integer from 1 to 2^32 - 1; whose `values` is missing or not an
  object; in which a field or a key stands twice, because the next write would keep
  only one of the two; or that holds a value which no message can carry
  (docs/dev/protocol.md): an integer above 2^53 - 1, a number out of range, half of a
  surrogate pair, or more than 99 nested containers. The contract allows 100, and the
  map of all settings in an answer is one of them.
- **`setAside {path, keptAs, detail}`** names the bad file, the copy and the reason
  in English. The reason has the place of the mistake or a name from the file, never
  a value. Core repeats `setAside` in every answer to `settings.get` until it ends,
  because one answer reaches one window and can be lost with it. Core does not
  announce it: a window that is open hears of it with its next `settings.get`.
- **`format`** rises only when an older program would misread the file. A new key
  never raises it. It is read before anything else.
- **A write that fails** answers `STORAGE_CANNOT_WRITE {path, os_error}`, with 223
  when the new file would be larger than 256 KiB. The file is then as it was, unless
  only the last flush failed ([storage.md](storage.md)).
- **`settings.changed {key, value}`** follows the answer whenever the file has a new
  value, so also when only the last flush failed. Every shell and test session gets
  it, the one that asked included. Only a request leads to it. After an edit by hand,
  or when a new window finds a bad file, the windows that are open show what they had
  read until they read again, which the slice test page does at each change of any
  setting.
- **A value with more than 99 nested containers** is refused with
  `IPC_FRAME_MALFORMED` before the file is touched, because no answer could carry it.

A request waits up to one second for a program that holds the file. If that was in
vain, the requests of the next 5 seconds try only once: core answers everything on
one thread, so that many requests for a file that stays held would otherwise stop
playback commands and heartbeats for a second each. If the file changes while a
write waits, core reads it again and changes the key in the new content.

The first setting is `ui.language`: `en`, `ja`, `zh`, or `system` for the language
of Windows, which is also what a missing or unknown value means (ADR-0016 item 17).
Core does not know the keys; a window that reads one decides what its values mean.

The log has `settings.changed {key}`, never the value; `settings.setAside` with the
fields of `setAside`; `settings.refused` with the code and its parameters; and
`storage.held` for a wait, as in [audio.md](audio.md). Two waits leave no line,
because `utai-storage` does not report them: one after which a read succeeded, and
one that ended because somebody else had changed the file.

## Document and commands

`utai-doc` is pure Rust: no clock, randomness, filesystem or OS calls. Its
document starts at revision 0 with no sample rate, tempo `[{tick: 0, bpm: 120}]`,
meter `[{bar: 0, num: 4, den: 4}]` and no tracks. Every successful command adds
one revision; replacing test-project content preserves that progression.
Failed commands change neither content nor revision.

Tracks preserve document order and their declared kind. The registered
capability descriptors are `audio` (holds clips) and `vocal` (no clips yet).
Tracks hold id, name, kind, gain, pan, mute and insertion-ordered clips. Clips
hold id, absolute source path, source start and length in sample frames,
timeline start in ticks, gain and fades in source frames. UUIDs are lowercase,
hyphenated and 36 characters. Names count Unicode scalar values.

The candidate command vocabulary is:

| Operation | Target and fields |
| --- | --- |
| `project.setFormat` | No target. Integer `sampleRateHz` 8000-384000; finite `bpm` greater than 0 and at most 1000. Refused while any clip exists. Replaces the single tick-zero tempo. |
| `track.add` | Optional unused UUID target; otherwise caller-supplied id. `name` 1-128 scalars, `kind` `audio` or `vocal`. Appends with gain 0 dB, pan 0 and mute false. |
| `track.remove` | Required track UUID, no fields. Removes the track and its clips. |
| `track.set` | Required track UUID; at least one of `name` (same range), finite `gainDb` at most 24 with no lower bound, `pan` -1 through 1, `mute` bool. |
| `clip.add` | Optional unused UUID target. Required `trackId`, `sourcePath`, integer `sourceStartFrame` and `timelineStartTick` at least 0, integer `lengthFrames` greater than 0. Optional finite `gainDb` at most 24 defaults to 0; nonnegative integer `fadeInFrames` and `fadeOutFrames` default to 0 and sum to at most the clip length. Requires format and an audio track. |
| `clip.remove` | Required clip UUID, no fields. |

Unknown operations, missing/unknown/mistyped fields, malformed UUIDs, duplicate
add ids, invalid values or forbidden state changes use `DOC_COMMAND_INVALID
{op}`, with the failing rule in the English detail. A well-formed missing
track or clip target uses `DOC_TARGET_NOT_FOUND {target}`. All track and clip
ids share one namespace. `MAX_SAFE_INTEGER = 9007199254740991` (2^53 - 1)
is the contract's largest safe integer. Source start, timeline tick, length,
each fade, converted start frame and start frame plus length must not exceed
it. A violation gets `DOC_COMMAND_INVALID`; content end therefore stays within
this bound. Paths accept absolute Windows drive,
UNC and extended-length syntax, with no NUL; core never opens source paths.

Commands are the only way to change a document. `Document::after` accepts an id
source and returns the document after the command, and the resolved command,
including created ids in `targetId` and all filled optional defaults. The document
before it stays as it is, which core needs until the change is recorded.

`Replay` makes a document out of resolved commands by the same rules, but in
place, without a copy of the document for each command, and with the used ids in a
set. It gives no ids: a command that adds something without one fails. A command
that fails can leave a part of itself behind, so the caller drops the `Replay`
then. `Replay::finish` is told the revision, because a replay does not count.
`Document::commands` gives the commands that make a document out of an empty one:
the format, then each track with its settings and its clips. Both are for the
command journal below. `OPERATIONS` lists the operations of the table; one that is
missing in it is unknown.

Public model access is read-only. Snapshot, graph, load-project and content-end views derive
from this model; the frame-based graph and load-project exist only after format
is set. Buses, sends and inserts are empty. Metronome is disabled for playback
and export. Empty content has end 0.

The public `tick_to_frame(tick, tempo_map, sample_rate_hz)` is the only
conversion used by command validation and graph generation. It accepts exactly
one tempo at tick zero and returns `Option<i64>`; invalid tempo, non-finite or
out-of-bound results return `None` instead of saturating. Its formula is:

```text
frame = round(tick * 60 * sampleRateHz / (480 * bpm))
```

It uses f64 and half-away-from-zero `f64::round`, with named resolution
`TICKS_PER_QUARTER = 480`. Device rate never enters this calculation. Unit
tests compare against independent i128 arithmetic over ticks 0-100000 at
three integer tempo/rate pairs, and also check negative and half-frame cases.

The diagnostic `wavPlayback` template takes required `wavPath` (absolute) and
positive integer `lengthFrames`, optional `sampleRateHz` (default
`TEST_SAMPLE_RATE_HZ`) and `bpm` (default 120). It resets content and applies
format, an `Audio 1` audio track and a whole-file clip at tick zero through the
command path. Splitmix64 seeded by `seed` supplies big-endian version-4,
variant-1 UUIDs. Equal starting revision and seed produce equal documents;
replacing content repeatedly preserves ids while revision grows by three.
Other templates use `DOC_TEMPLATE_UNSUPPORTED {template}`. Unknown or invalid
parameters use `DOC_COMMAND_INVALID {op: doc.newTestProject}` atomically.

## The document at work

`crates/utai-core/src/document.rs` keeps two documents apart: the **recorded** one,
which the journal has, and the **latest** one, which also has the changes that are
on their way to the disk. A new command applies to the latest document. Everything
that anybody is told comes from the recorded one: the answers, `doc.changed`,
snapshots, the project of the audio process and exports (ADR-0002 item 8a). So a
request for a snapshot never waits for the disk, and nobody sees a change that
could still be refused.

**On the way to the disk.** A command goes at once, alone, when nothing is on its
way. The commands that come meanwhile wait, and then go together as one group with
one flush. When the group is recorded, each sender gets its answer, then every
window one `doc.changed` for each command, and audio one project with all of them.
A group is full at 1 MiB; the next command begins another one. An `export.start`
waits for the commands before it and exports exactly their document: a group that
an export waits for takes no more commands. After 10 s it gets `IPC_TIMEOUT` (component
core, timeout_ms 10000) and is not begun, but the changes go on waiting, because nobody
can say yet what becomes of them. `doc.newTestProject` is a job of its own.
Each of them counts until it has its answer. When 1024 wait, or 4 MiB of commands and
paths, the next one gets `IPC_TIMEOUT` (component core, timeout_ms 0) at once.

**A change that cannot be recorded** is not made, and neither is anything that waits
behind it, because it was checked against a document that never came to be. Each
sender gets the same error:

| Error | Meaning |
| --- | --- |
| `JOURNAL_WRITE_FAILED {path, os_error}` | The journal cannot be written now, or cannot be read again before the change. |
| `STORAGE_FORMAT_NEWER {path, format}` | A newer version has written the journal meanwhile. |

Core keeps its document, and the next change tries everything again. Two values of
`os_error` do not come from a disk that fails. 80 with the path of the journal says that a
file came to its place where core had found none, for example a copy that the user put
there: the file wins, as below, with this change or with the next one. 183, or 80 with
another path, says that somebody took the name `kept-<n>` in the moment in which core gave
it to a file; the next change takes the next number.

**Another document in the file.** If the journal has another document than core, that
one becomes the recorded and the latest one, whatever its revision is
("The thread" below says when). The changes that waited are refused as above, and every
window gets `doc.changed` with `refetch: true`. The revision that it carries can be
lower than the last one, or the same with other content, so a window fetches everything
again and compares no numbers. Audio stops and lets go of the old document before it gets
the new one ("Taking audio over" below).

The document that core had was confirmed, so core first writes it to a file beside the
journal, `document.utai-journal.kept-<n>`, which is a whole journal itself, and `setAside`
says so with the reason `replaced`. Only a document of which no change was ever recorded is
not kept. If that file cannot be written, core keeps its document, which can still be read,
and the changes get `JOURNAL_WRITE_FAILED` until it can: the next change tries it once more.

Core writes such a file, once, also where its document stays: if a newer version wrote the
journal, if the other document is damaged and cannot be set aside yet, or if the journal has
less than core and cannot be written again. Core can end at any time, and no other file has
what it had confirmed. The log has the name. If the journal gets the document of core again
later, the file stays beside it.

**While the journal is opened**, core is ready and serves everything that needs no
document. The other requests wait up to 10 s, in their order, and then get `IPC_TIMEOUT`
(component core, timeout_ms 10000); the limits of number and size above hold for them
too. Audio that worked for a core before goes on with what it has, and Pause, Stop and
the rest of the transport reach it. When the document is there, audio gets the project,
every window gets `doc.changed` with `refetch: true`, and the requests that still wait are
carried out. If there is no document, every window gets that notice too, with the revision
0. So a window whose own limit for a request is shorter than an opening still learns how it
ended.

**Without a document**, each request that needs it gets the reason: `STORAGE_CANNOT_READ
{path, os_error}`, `STORAGE_FORMAT_NEWER {path, format}`, `STORAGE_CORRUPT {path}` or
`JOURNAL_NOT_REPLAYED {path, starts, before}` ("The mark" below).
Core never puts an empty document in the place of one that it cannot read. After
`STORAGE_CANNOT_READ` it opens the journal again every 5 s by itself, because whatever
holds the file or the drive can go away; after the other errors only the user can go on. A
try that ends with the same error tells nobody, so a window whose request ran out of time
has to ask again.

If the file itself is gone after such an error, core says so with `os_error` 2 and goes
on trying, because it may come back; only `new` begins an empty document then.

The user can choose with `doc.recover`. `again` opens the journal at once, for example
after a good copy was put in its place. `new` keeps the journal under another name and
begins an empty document. `before` keeps it too, and begins with the document as it was
before the record at which core ended; if core had replayed all of them, without the last
one. It is there only while the error is `JOURNAL_NOT_REPLAYED` with `before: true`, and
gets -32602 otherwise. If it finds nothing to leave out, or a journal of another length than
the one that core left alone, the file stays, and it gets that error with `before: false`,
which then is the reason for the other requests too.

If the journal cannot be kept, there is no other document: the
file stays, `new` and `before` get `JOURNAL_NOT_KEPT {path, os_error}`, and the other
requests go on getting the reason from before. No choice of the user deletes a journal, and
nothing that core does by itself; only `doc.newTestProject` of a diagnostic build puts its
project in the place of the old one. During each of these tries the other requests wait as
above, 10 s for all of them together. An `again` that comes meanwhile gets the result of
that try, and a `new` or a `before` is carried out after it if it still can be.

**What the user has to know about the file** is in every snapshot as `setAside {reason,
path, keptAs, detail}`, also after a restart of core in the same run. What comes about only
while core ends is told by the next run:

| `reason` | `keptAs` | Meaning |
| --- | --- | --- |
| `damaged` | present | The document lacks the changes from the damage on. The file was kept. |
| `damaged` | absent | The same, and the file is still in its place, because it cannot be kept now. The document can be read, and each change gets `JOURNAL_WRITE_FAILED` until the file can be kept. Core has closed it, so the user can move it away too, and the next change then begins a new one. |
| `altered` | present | The file was not as core had written it. It was kept, and core goes on with the document that it has. Nothing is missing. |
| `replaced` | present | Another document was in the place of the journal, and that one is the document now. `keptAs` has the one that core had before. |
| `before` | present | The user chose the document without its last changes, because core had ended each time that it opened all of it. `keptAs` has all of them. |
| `new` | present | The user chose a new document. |

There is one `setAside`, the newest. But an `altered` file never takes the place of
another one of the same run, because the user misses nothing in it; the log has its new
name. If the file with the other document was damaged too, `detail` says where that one is
kept. `detail` is English, for a log or a report. If a change makes another
`setAside` of it, every window gets `doc.changed` with `refetch: true` after the notices
of that change.

The slice test page tells the user all of this in the language of the window, with the
texts of `locales/<language>/document.ftl` and those of the errors: that the document is
still being opened, why there is none, that a choice was not carried out, and one text for
each row of the table, with the path of the file. A newer file, one that is gone and a lock
that another UtaiEditor holds have texts of their own, because those of the errors would
send the user the wrong way. While there is no document the page has the buttons for `again`
and `new`, and asks once more before it sends `new`. The button for `before` and the text
that says what it leaves out are there only if the error has `before: true`. After the
answer the page reads the snapshot again, whatever the answer was. The product page has none
of it yet.

## The command journal

The journal records every change of the document, so that the next core can make
the document again (ADR-0007 items 10a to 10f). Its format, its reader and the thread
that owns it are in `crates/utai-core/src/journal`. The next start opens with the
document of the journal, because a project cannot be saved yet.

### The file

`recovery/document.utai-journal` below the data root is UTF-8 text:

```text
5f3a9c01 {"utaiJournal":1,"document":"<uuid>","revision":1204,"base":1}
77b0e2d4 {"commands":[{"command":{"op":"project.setFormat","fields":{...}}},{"command":{...}}]}
0c91aa37 {"revision":1206,"commands":[{"command":{...}},{"command":{...}}]}
```

- **A line** is the CRC-32 (IEEE) of its JSON text in 8 lowercase hexadecimal
  digits, a space, the JSON text and a line feed.
- **The header** has the number of the format, the id of the document, the number of
  records that form the base, and the revision after the base. `setAside {run, path,
  keptAs, reason, detail}` names a file that was kept, and the run that tells it. An empty
  `run` stands for the next one, whose first core puts its own id there.
  `reason` is absent for `damaged`, and one that a build does not know counts as that.
  `test: true` marks a document of `doc.newTestProject`, also after later commands.
  Only a build with the Cargo feature `diag` has that method, so no release writes the
  mark. Tests remove a journal with it, and no other one ([harness.md](harness.md)).
- **The base** is the commands that make the document as it was when the journal was
  started. Its records have no revision.
- **Each later record** is a group of commands that was written and flushed in one
  call. Its revision is the one before plus the number of its commands.
- **A command** has the ids and defaults that core filled in. It stands in an object
  of its own, which can get more fields.

A group takes no command that would make it longer than 1 MiB; a longer command has a
group of its own. The reader takes no line above 4 MiB. It checks each command like
one that arrives over the pipe, and applies it by the same rules.

The number of the format rises when an older build would misread the file, so with
every new command and every new field of a command. A build reads every format that a
release has written. Fields that it does not know are ignored in the header and in a
record, but not in a command.
`tests/format-1.utai-journal` holds every command of format 1; a test fails when the
document knows a command that is missing there. The file is never changed: a new
format gets a sample of its own.

### Opening

Whoever opens the journal takes `recovery/lock` first and keeps it, because a start
anew closes the journal for a moment ([storage.md](storage.md)).

| Found | Result |
| --- | --- |
| no journal | an empty document; the file comes with the first change |
| lock or journal held, no right to read the journal or to write the lock, data root gone, any read error | no document; the file stays. The wait is about a second for each thing that is held: the lock, the journal, a locked part of it |
| a newer format | no document; the file stays |
| header or base damaged, or the file ends inside them | no document; the file stays. A part of a base is a document that never existed |
| behind the base, a rest without a line end | an append that never finished, so nobody was told that it is recorded. It is cut off |
| behind the base, a line that is damaged, has a wrong revision or fails in the replay | the document before that line. The file is kept as `document.utai-journal.kept-<n>`, and a new journal begins with that document |
| a journal that cannot be written, flushed, cut or set aside now | the document, but each change is refused until that works |
| the last two openings in this run ended core | no document; the file stays and is not read ("The mark" below) |

A good journal is flushed at its opening, because a core that ended before the flush of
its last record leaves that record only in the memory of Windows. Without a document the
journal is closed again and the lock is kept, so that a user can put a good copy in its
place, and the next `Open` sees that. No journal means an empty document only if this core
has not met one: once an opening has failed at the journal itself, a missing one is a
`STORAGE_CANNOT_READ` with `os_error` 2, until it is back or a `New` comes.

A line end that is damaged in the very last record looks like an unfinished append.
That record is then lost with no more than a line in the log.

### The mark

A journal can hold something that ends core each time it is replayed. Started again and
again, core would never get to the point where it can say so. So `recovery/replay.mark`
says how far an opening got (`mark.rs`):

```text
<run id> <openings in a row> <place>
```

- **The place** is the number of the record that is read and applied, counted from the end
  of the base, or 9999999999999999 after the replay. It is 0 as long as nothing could be
  left out: in the header and the base, and after the replay of a journal that has only
  those. It is written before each record, over the one before it and without a flush: it
  has to outlive the process, not the machine ([storage.md](storage.md)).
- **An opening counts** from its first byte until core has had the document for 30 s,
  because the first load of audio can end core too. Then the mark is removed. It also goes
  when a core that has a document is asked to end, when an opening ends with an error, and
  when a `New` or a `Before` has begun a new journal.
- **After two openings in a row that ended core**, the next core of the run does not read
  the journal: `JOURNAL_NOT_REPLAYED`, where `starts` is their number and `before` says
  that the place is not 0. Only the user can go on, with `doc.recover`. With `again` core
  opens the journal whatever the mark says, also if the file is held at first. That opening
  counts on: if it ends core too, the next core asks at once.
- **A mark of another run** never counts. The user can close UtaiEditor during a long
  replay as often as they like, which ends core like a crash does; the next start opens the
  whole document.
- **Without a mark** an opening goes on and does not count, for example if a program holds
  that file. A mark that a program holds for more than a second when it should go stays and
  counts. In both cases the log has `journal.markFailed` with the OS error.

Core touches the mark only while it holds the lock. The end of a core that has nothing to
do with the journal counts as well if it comes within the 30 s: two of them in a row also
lead to the question, and `again` answers it.

### The thread

`core journal` alone touches these files, so that heartbeats, playback and snapshots
go on whatever the disk does. It takes one job after the other and gives each one
answer:

| Job | Answer |
| --- | --- |
| `Open`; with `again` if the user asked for it | the document, or why there is none |
| `Settled`, 30 s after an `Open` that gave the document | the mark is gone |
| `Append`, a group and the document after it | the group is on the disk, or it is refused |
| `Begin`, the document of `doc.newTestProject`; only with the Cargo feature `diag` | the journal starts anew with it, under a new document id, or it is refused |
| `New` | an empty document. A journal that is there is kept as `kept-<n>`; if that fails, it stays, and there is no document |
| `Before` | the same with the document up to the place of the mark. The new journal has the base and the records of the old one up to there, so that a `Before` can follow this one too. If the old one has no such place, or another length than the journal that core left alone, it stays, and there is no document |
| `End`, the last job, after `session.shutdown` | the disk has what was recorded, and no group that was refused, or why not |

Every answer also has what the user has to know about the file: the one that was set
aside in this run, even if a core before this one did it, or the damage of one that could
not be set aside yet.

- **An append that fails** is cut off, and the change is refused. If the cut fails too,
  nobody knows what the file holds, and the next change reads the file again before
  anything is written. Until then the thread tries the cut again every second, and `End` tries
  it once more, both with the file as it is open. If that did not help, `End` reads the file
  like a change does. A refused group that none of this could cut off before core ended stands
  in the file, and the next core has it in its document.
- **`End`** reads the file only if there is a doubt about it. If core has a change that the
  file lacks, the table below holds as for a change, and the header says what the next run
  tells the user. For a newer format only the log has the name of the kept file. Whatever
  else is wrong with the file stays for the next core.
- **Reading the file again** gives the lock back and takes it again. It also happens
  after a flush or a start anew that failed. When there was no journal at the opening, the
  first change looks for one too, but keeps the lock. The file then decides:

| Found | Result |
| --- | --- |
| what was recorded, and behind it at most the refused group or a part of it | that is cut off, and the change is recorded |
| no file | a new one begins with what was recorded, and the change is recorded |
| fewer records of the same document, a damaged header or base, or damage behind what was recorded | the file is kept as `kept-<n>`, a new one begins with what was recorded, and the change is recorded |
| a file that is held or cannot be read | the change is refused, and core keeps its document |
| a newer format | what was recorded is kept as `kept-<n>`, the change is refused, and core keeps its document |
| anything else | **the file wins**: what was recorded is kept as `kept-<n>`, the change is refused, and the answer has the document of the file. If that file is damaged, it is then set aside, as at an opening |

If one of these steps fails, the change is refused, core keeps its document, and the next
change tries it again. If a new journal cannot be made, what was recorded is kept as
`kept-<n>`. After the file won, the thread starts the journal anew at once, so that a later
core of the run finds in its header what the user has to know. If that fails, it tries it
again after each change.

- **Starting anew.** When the journal has grown by 4 MiB, or by its base if that is
  longer, the thread puts a new one in its place, after the answer. If that fails, for
  example because a program is reading the file, the thread reads the old file again. It goes
  on with it and tries again after the same growth, or it makes the journal again if the file
  is gone or has less by now.
- **A new journal that is in its place but cannot be opened** counts. So `Begin` can be
  refused with its own document in the answer: the one before it is gone.

The log has `journal.tailCut` with the number of bytes; `journal.damaged` with the
reason, the revision of the document that core goes on with and `keptAs`, if the file
could be kept; `journal.replaced` with the revision of the document that core had and
`keptAs`, the file that it wrote beside the journal; `journal.notStartedAnew`, where
`replaced` says if the new file is in its place; `journal.notReplayed` with `starts` and
`place`, when core leaves the journal alone; `journal.markFailed` with `os_error`, if the
mark could not be written or removed; `journal.waited` for a group that took more than a
second; and `storage.held` for each wait. In no log are a wait for the lock that ended
well, one of `New` for the journal, and one that ends like the failed opening before it,
because core tries a held file every 5 s.

## Audio, transport and exports

Core verifies audio's role after Ready. It retries missing/busy pipes and other
transient failures after 100, 250, 500 and then 1000 ms without limit. Version,
capability or malformed-handshake errors, connection failure with OS error 5,
and a non-audio peer retry every five seconds. A Ready connection's end always
uses the short steps; five seconds of uptime resets those steps. Every permanent
failure is logged, without a repeat count. Transient failures are counted in
runs: a failure that starts a run (the first one, the first after a Ready link
or after a permanent failure, or one whose code differs from the previous
failure's) logs at once with repeats 1, and repeats of the same code log at most
once per 60 seconds with the run's count. Listener accept failures use 50 ms
backoff doubling to two seconds; any accept attempt that does not fail resets
the backoff and ends the run, and `listener.acceptFailed` follows the same run
rule. Neither audio-link nor listener failures are logged once core has set
their stop flags, which it does when it shuts down or exits.

### Taking audio over

An audio process outlives core, so the one at the other end of a new link can play a
project and write exports that another core began. Playback that had no core for more than
5 s is held by then ([audio.md](audio.md#sessions-and-shutdown)). The pure part of what
follows is `crates/utai-core/src/takeover.rs`; it has no clock and no link.

1. **Describe first.** `engine.describe` is the first request on every link, and until
   its answer is there core sends nothing else. Notices that come before the answer are
   dropped, because the answer tells what they told.
2. **Take over.** The sequence of transport goes on above the last one that audio has
   seen, so that the windows never see it go back. The engine status is running with the
   epoch, `core.audioUp` is logged once for the link, and the windows get the state of the
   transport. Exports become tasks, or end the ones that core has ("Exports" below). An audio
   process that took the place of one that this core had gets its place and the project before
   that ("While audio is away").
3. **Compare.** Audio plays what it has until it gets something else, also when it cannot
   load that. So core never leaves it a project that is not of the recorded document:

   | What audio has | What core sends |
   | --- | --- |
   | Nothing | The project, if there is one |
   | The same document at the revision of core or a lower one | The project. Playback goes on. |
   | A higher revision: the end of the journal was lost | `stop`, a project without tracks at revision 0, the project |
   | Another document, because core took one over from the file or the user began a new one | The same |
   | Anything, and there is no document, or one without a format | `stop`, the project without tracks |

   The project is sent also when audio names the revision that core has, because a
   revision counts the changes and does not say what they were. Revision 0 is not nothing:
   the project of the core before can still be on its way in audio, which then plays it as
   soon as it is loaded. Audio has nothing only if it names revision 0, has not taken a
   transport command yet and has got no project of this core over an earlier link, or once core
   has sent it the project without tracks. If a transport command has gone to it since then and
   another document takes the place of the recorded one, it counts as one with another document
   all the same: audio plays without a project too, and would go on with the new one.

   One case is left. An audio that names revision 0 and has not taken a command yet can still
   have a project of the core before on its way. If the document is another one by then, a Play
   sounds that project until the one of this core is loaded.

The same comparison runs when a link is described, when an opening of the journal ends,
after each group of recorded changes, and when another document takes the place of the
recorded one. While the journal is being opened, core does not know yet what the document
is, so audio goes on with what it has. The same holds after an opening at the start of core
that ended with `STORAGE_CANNOT_READ`, until core has opened the journal once more by itself, 5 s
later: a virus scanner that holds the file for a moment must not end the sound. A try of the
user in between does not count, and does not put off that of core. If that try of core fails
too, or after any other error, audio gets what the table says for no document.

Core cannot work with audio that does not answer `engine.describe`, or does not take the
`stop`, the project without tracks or its place. If one of them cannot be sent, is refused or has no
answer after 10 s, core closes the link, and the next one begins with `engine.describe`
again.

**What waited.** Requests can wait for the answer to `engine.describe` ("While audio is away"
below). While the journal is being opened and audio has no project, a Play and an export go
on waiting in the same way, for up to `CORE_AWAY_MS` (5 s) from the start of core: there is
nothing to play yet. The rest goes to audio at once, above all a `stop`. When audio is
described or the opening ends, transport goes first, so that it acts on what the user hears,
then come the steps of the comparison, then the exports, each of the document that was
recorded when it came.

**Play tells the truth.** A Play gets an error instead of an answer that promises sound:

- the error of the document if there is none, also while core opens the journal again and
  while audio still has a project of the core before;
- `IPC_TIMEOUT` (component core, timeout_ms 0) while the journal is being opened and audio
  has no project. Audio would count on in silence and begin to sound whenever the journal
  is open;
- the error of the load if audio has no state of the document because the load failed or
  takes longer than 10 s, or `AUDIO_LOAD_ENDED` if core keeps the project back ("While audio is
  away");
- `IPC_TIMEOUT` (component audio, timeout_ms 0) as long as audio has not confirmed that it
  let another document go. Audio loads on a thread of its own and takes Play at once, so a
  Play behind the project without tracks could still sound the old one.

A document without a format has nothing to play, and that is no error. Neither is a project
that is still being loaded: audio plays an earlier state of it, and before the first one it
counts on in silence until that is there. Only with a new audio process in the place of
another one a Play waits for the first load.

### While audio is away

Audio is away when its link has ended, when the guardian has said that the process with that
link ended, or when core itself has let the link go. The first of these counts, and those that
follow change nothing. Core tells the windows and nobody else does: no notice about the sound
comes from the guardian or the shells. What is decided without a clock and a link is in
`crates/utai-core/src/takeover.rs` and `crates/utai-core/src/line.rs`.

1. **At once** each window hears `engine.status` `restarting` with `AUDIO_RESTARTING`, and then
   `transport.stateChanged`. The transport stands where audio told of the sound last ("Project
   and transport" below): `playing`, `paused` and `held` are `paused` there, and `stopped`
   stays. The epoch is that of the audio that is gone. A window that opens later hears the same
   two. What audio sent before its end and core reads after that can still change the frame, and
   never lets the transport play. No later status says anything of the transport: a window goes on
   showing the last one until core tells another.
2. **Audio stays off** if its end has an `error`, or was a clean exit. The status is `down` with
   that error, or with `PROC_STAYS_OFF`, until the guardian tells that audio starts or is started
   again, or core ends. The guardian does that when the user asks for it (below), and after
   `PROC_NOT_ENDING` by itself, once the old process has gone.
3. **After 30 s**, counted from the time when audio went, or when the guardian last said that it
   starts it (again), the status is `down` with `IPC_PEER_GONE` if no audio has been described.
   Core goes on looking for one, and `running` can follow. The same goes for a core that has never
   had audio, whose status is `down` without an error before that.
4. **With the next link** audio is described, and its epoch says which audio it is:
   - **The same epoch:** only the link was gone. The windows hear `running` and what audio says of
     itself, also that it plays.
   - **Another epoch:** the process is new and stands at the beginning. Core sends it `seek` to the
     frame that the windows see, `pause` if the transport is paused there, and then the project. The
     place comes first, so that a load that is slow or refused does not hold it up. Between the two
     requests the transport is `stopped` at that frame, and the windows can hear that too. The
     status stays what it was until audio has answered to the load. Then it is `running`, with the
     error of a load that was refused. A Play and an export wait for that, in the line and with its
     limit; other requests go to audio behind the place. If the load has no answer after 10 s, the
     status is `running` with `IPC_TIMEOUT`, and only the wait is over: when the answer comes, the
     status loses the error and a Play is heard. If there is no project to send, or core keeps it
     back, the status is `running` at once.

   A new audio process never plays by itself: it plays only for a Play that it gets.

**The place belongs to the document.** If another one takes its place while audio is away, or
`project.setFormat` is recorded, which gives the frames another length, the transport is `stopped`
at 0, and what the ended process had said before does not move it any more. A Play, a seek or a loop
that waits when another document comes is answered `accepted: false`, also if it waits for a load:
nobody hears another document for a Play of the one before. If a new audio process names a higher
count of Stops of the report window than core knows (`stops`), the user has pressed Stop since, and
the transport stays `stopped` at 0 too. Lost with the process are its loop and the place to which a
`stop` returns, so a `stop` returns to 0 before the next Play. Core keeps the place in its memory
only: if core ends too, the transport is stopped at 0.

**A Stop of the report window while audio is away** comes from the guardian, as
`transport.stopAll {stops}` ([report-window.md](report-window.md#stop)), because no audio process
could take it. Core does what it does with a `stop` of a window: the transport is `stopped` at 0,
each Play that waits is taken back, and a seek or an export that waits stays in line. The windows
hear the new count with the transport, so a Play that the user presses after that is newer than the
Stop, and audio takes it. The answer `stopped` says whether the count was new. If it was not, a new
audio process has told of this Stop first, and core does nothing: the user can have pressed Play
since. A core that has had no audio yet has no place to show, and keeps the count. Core does nothing
either once it is asked to end, because then it stops audio itself.

Core can get this also while its link to audio is there: if the process has just ended, or if only
the guardian could not send it anything. Then audio gets a `stop` at once, over this link or the
next one, and what it had said before that moves the transport no more.

**A project that ends audio.** If audio ends before it has answered to a load of the recorded
document, the load may be the reason. After two such ends in a row core keeps the project back: it
does not send it again by itself, also not after a change or over the next link, so that audio is
not started and ended until the guardian gives it up. Audio is there for the rest and gets its
place. The status is `running` with `AUDIO_LOAD_ENDED {times: 2}`, a Play and an export get that
error, and editing goes on. An end counts when the next audio names another epoch, so the end of a
link alone does not, and it counts also if the load was open for more than its 10 s. Every answer to
a load of the document, also a refusal, sets the count to 0. So does another document, whose project
core sends at once. Core has the count in its memory only.

**The user starts the sound again** with `engine.startAgain {}`. What core does depends on why
nothing sounds:

- **Audio stays off.** Core asks the guardian with `proc.startAgain`
  ([guardian.md](guardian.md), "What core asks for") and answers when the guardian has. If there
  will be a new process, core looks for its link again, and the windows hear `restarting` before
  the answer. From there on all is as after any other end: the 30 s count from now, and the new
  process gets the place and the project. If the guardian refuses, the window gets its error and
  the status stays, and if it has not answered after 10 s, `IPC_TIMEOUT` (component guardian,
  timeout_ms 10000). It is asked for one start only, so if this process ends too while the restarts
  still count, audio stays off again at once.
- **Core keeps the project back.** Core sends it once more, and says `restarting` until audio has
  answered, so that a Play waits for it. If audio ends in this load too, core keeps the project
  back again at once, and `times` is one more.
- **Neither.** The answer is empty, and nothing happens: two windows can ask at once.

If both are the case, the first request starts audio, and the second one sends the project. Once the
end of the program has begun, the request gets `IPC_TIMEOUT` (component core, timeout_ms 0).

What had been sent to audio gets `IPC_PEER_GONE`, whose detail says that audio may have carried it
out. Core never sends it again. What comes while audio is away:

| Request | What it gets |
| --- | --- |
| `stop`, `pause` | `accepted: true` at once. The windows see the transport stopped at 0, or paused where it stands. Each Play that waits is taken back and answered `accepted: false`. |
| Other transport, `export.start` | It waits in line, in the order in which it came, for up to `CORE_AWAY_MS` (5 s). After that it is never carried out, because nobody wants to hear a Play that was pressed long ago. It gets the error of the engine status, or `IPC_TIMEOUT` (component audio, timeout_ms 5000) from a core that has had no audio yet. |
| Any of these when audio stays off | The error of the engine status at once, also for what waits. A `stop` and a `pause` are accepted, because nothing sounds. |
| `task.cancel` | `accepted: false`. The export ends in a moment, or goes on because only the link was gone. |

- **A `stop` or a `pause` that was accepted reaches audio as long as this core lives.** If only the
  link was gone, the sound goes on until audio gets the command. So it keeps its place in the line
  without an end of its time, and goes again if the link ends before audio has answered. If audio
  does not answer it for 10 s, core lets the link go, and the next audio gets it. Core has it in its
  memory only. If core ends first, the sound goes on as after every end of core: for 5 s, or longer
  if another core takes audio over by then.
- **The 5 s end earlier in a young core.** What comes in the first 5 s of core waits until core is
  5 s old, because it can have waited in a shell before ([protocol.md](protocol.md), "Relays").
- **When a session ends**, what it has in the line is dropped, but not a `stop` or a `pause` that was
  accepted. Nobody is left who could hear of an export that is dropped so, and it was never a task,
  so the log says it (`core.exportDropped`).
- At most 1024 requests wait. The next one gets `IPC_TIMEOUT` (component audio, timeout_ms 0), and
  a `stop` or a `pause` always finds room.

### Project and transport

With format set, every connection and every group of recorded changes sends the whole
`engine.loadProject`, unless core keeps the project back ("While audio is away"); core does not
use `engine.applyEdits`. Its answer supplies the epoch. Engine notifications suppress identical
states, epochs and errors; load errors report running with any known epoch and the error, until a
load succeeds or another document takes the place of this one.

Core assigns transport sequence numbers across all sessions and audio
reconnections. A client's own `seq` has no meaning outside that client. Commands
that are refused, that wait, or that are above the forwarding cap consume no sequence; a send
that then finds no room consumes one, and so does what puts the transport elsewhere while audio is
away: a `stop` or a `pause`, a Stop of the report window, another document or another format.
Results and errors return to the requesting session unchanged; answers for departed sessions
are dropped. Audio's transport notices are retained and broadcast unchanged while audio is
there, except that `stops` is never lower than the count that core knows; the stand-in never
advances time itself.

Core also keeps one frame, where the sound was when audio told of it last. Every
`transport.stateChanged` and every answer to `engine.describe` replaces it. A
`transport.position`, which audio sends about every 100 ms while it plays
([audio.md](audio.md#transport-generations-and-positions)), replaces it only if it has the
epoch of the last state and that state is `playing`. No window gets a position, because the
clock record is there for that ([protocol.md](protocol.md)). The windows see the frame once
audio is away, and the line `core.audioDown` has it.

A Play carries the count of the Stops of the report window (`stops`) that its window knew, so
that audio can refuse one from before the last Stop ([audio.md](audio.md)). Core changes none,
and counts no Stop itself: it knows the highest count that audio or the guardian has told it. It
answers a Play with a lower one `accepted: false`, because audio may not have heard of that Stop.
If the one of a Play is missing, core sets that, and it does so when the command comes and not
when it is sent: a Stop that comes while the command waits is newer than it. A core that has
heard of none yet sets it from the answer to its first `engine.describe`. An interface has to
show the user that a Play was answered `accepted: false`, because that is no error and nothing
else says why it stays silent.

Audio requests time out after 10000 ms. Late answers are dropped, except that to
`export.run` ("Exports" below) and that to `engine.loadProject`: audio decodes whole
sources within a load, so a large one can take longer. The engine status has the
`IPC_TIMEOUT` until the answer is there, and then what that says. At most 1024 transport
requests wait, and at most 1024 to cancel the same export; other requests to audio do not
count. Cap overflow or `NoRoom` returns `IPC_TIMEOUT {component:
audio, timeout_ms: 0}`; its English detail says the request was not sent to
audio. Only timeout_ms 10000 says audio may have carried it out. A send error
while the sender can no longer send is `IPC_PEER_GONE` (audio), including the
interval before Ended is dispatched; message refusal errors pass through.
Load-project errors become engine status errors.
Application and IPC errors use `RpcError::application`.

### Exports

Export validation checks: audio ready, then an absolute output file path whose
last component (splitting on either Windows separator) is a file name that
Windows takes as it stands ([storage.md](storage.md), "Names"), then a nonempty
range. A name such as `song:1.wav` would otherwise write into a stream of the
file `song`, and `song.wav.` would replace `song.wav`. With the ending of the partial file
the path must not be longer than Windows takes, 32767 characters. Errors are `IPC_PEER_GONE`
(or the error of an end after which audio stays off, as for `transport.command`),
`EXPORT_PATH_INVALID {path}` and `EXPORT_RANGE_EMPTY`, respectively. The default
range is `[0, content end)`. No format, no clips, negative start or start at or
past end is empty. Other format fields pass unchanged to audio.

An export gets a random version-4 UUID and a log timestamp. First its record goes to the
disk ("Records of exports" below). Then core sends `export.run` with the revision of the
document; audio renders no other ([audio.md](audio.md)). If a load failed or
could not be sent and none has been sent since, core sends the project again
before `export.run`, so an export works as soon as the cause is gone. If that
cannot be sent either, `export.start` gets the error of the send and audio gets
no `export.run`. The same goes for a link that has ended while the record was written, and for a
project that core keeps back (`AUDIO_LOAD_ENDED`).

Audio writes the partial file `<output file name>.<first eight hexadecimal task-id
digits>.utai-partial` beside the new file, and gives it the name of the new one at the end, in
one step. It also removes the partial file of an export that fails or is cancelled. Core
touches that file only when no audio process works on the export any more.

Only when audio has taken the export, core answers its task id and broadcasts a running
task with zero completed frames and the range length as total. Audio progress updates the
task table, which
emits at most `TASK_UPDATE_HZ` nonterminal updates per second and retains the
latest withheld progress for a timer tick. Terminal updates bypass throttling.
Terminal tasks are immutable; refused mutations are logged. Task listing keeps
all running tasks and the most recent 256 terminal tasks, evicting by completion
order. Running tasks list by id, followed by terminals in completion order.

An export refusal or failed outcome without an error gets `EXPORT_FAILED`.
Other errors are retained. Completed, failed, cancelled and lost outcomes set
the corresponding terminal task state, with an end timestamp captured by core.

What core knows of an export that has not ended is one state. The pure function `step` in
`crates/utai-core/src/exports.rs` says what follows:

| State | What happens | What follows |
| --- | --- | --- |
| Recording: the record is on its way to the disk | It is there | Audio gets `export.run`; Asked |
| | It cannot be written, another document takes the place of this one, or core is asked to end | `export.start` gets the error, and there is no task |
| | 10 s | The same with `IPC_TIMEOUT` (component core) |
| Asked: audio has not answered `export.run` | Audio takes the export | `export.start` gets the task id; Running |
| | Audio refuses it | `export.start` gets the error, and there is no task |
| | 10 s | `export.start` gets `IPC_TIMEOUT`. No window has the task id, so the export becomes a task and core sends `task.cancel`; Cancelling |
| | The link ends | `export.start` gets `IPC_PEER_GONE`, and the export becomes a task; Running |
| Running | A window cancels it, or core is asked to end | Core sends `task.cancel`; Cancelling |
| | Audio cancels it by itself, which it does only when it is asked to end | The task ends as failed with `EXPORT_INTERRUPTED {path}` |
| Cancelling: audio has not answered `task.cancel` | Audio accepts it | The windows that wait get `accepted: true`, and the record says so; Cancelled |
| | Audio does not | They get `accepted: false`, or the error; Running, or Deciding if no window has asked for the cancel |
| | 10 s | They get `IPC_TIMEOUT`; Settling |
| | The link ends | They get `IPC_PEER_GONE`; Running |
| Cancelled: audio has accepted, so there can be no new file | 10 s, also without a link, or audio does not have the export any more | The task ends as cancelled, and core removes the partial file if it is still there |
| Deciding: the new file gets its name in this moment, or the export has ended | 10 s | Settling |
| | The link ends | Running |
| Any but Recording, Cancelled and Settling | Audio does not have the export any more | Settling. Who still waits gets the task id, or `accepted: false` |
| Settling: core looks at the partial file | It was there, nobody was writing it, and core has removed it | The task ends as failed with `EXPORT_INTERRUPTED {path}` |
| | It is not there, somebody has it, its folder cannot be reached, or 10 s | The task ends as lost with `EXPORT_LOST {path}` |

From Asked on, the end that audio tells is the end of the task, also in Settling, where audio
was only slow. What comes after an end changes nothing. An error that answers `export.run`
after the 10 s ends the task as failed.
All windows that cancel an export share one `task.cancel`; in Cancelled they get
`accepted: true` at once, and in Deciding `accepted: false`. No user cancelled what core
cancelled by itself, so where the table says cancelled, such an export fails: with
`IPC_TIMEOUT` (component audio, timeout_ms 10000) if audio did not answer `export.run`, and
with `EXPORT_INTERRUPTED {path}` if core was asked to end. Only if the link ended before audio
had accepted, core no longer knows whose cancel it was. If the `task.cancel` after an
`export.run` without an answer cannot be sent, core closes the link, and the next one tells
whether audio has the export.

The 10 s are the limit for every answer of audio, not the time that a cancel takes: audio
looks for one before each block that it renders ([audio.md](audio.md)). After them core gives
up only the export; it does not end audio.

The end of a link says nothing about the exports that audio is working on, so their
tasks go on. The answer to `engine.describe` on the next link has every export that runs,
with its progress, and how the last 16 ended ([audio.md](audio.md)):

- One that core has goes on with that progress, or ends as audio says.
- One that core does not have was begun by a core before it. If it runs, it becomes a
  running task and the windows hear of it. If it ended, it only enters the table, because
  its end may have been told already; without an end timestamp, since nobody knows it. So a
  window that knew it as running asks with `task.list` after each new link to core, and
  again when `engine.status` says that audio runs or stays off: only then core knows what
  audio has. If the export is not in that answer, nobody knows its end, and the window
  shows it as lost.
- One that core has and audio does not name is an export that audio does not have any more.
  So are all of them when the guardian says that the audio process that had the last link
  ended, or that audio stays off, but only after everything that this link still delivers: an
  outcome that audio sent before its end counts.

Then the partial file shows what core can tell (ADR-0033). While it is there, there is no new
file, because the new one gets its name in the step that takes the partial file away. So the
task has failed. Without it audio can have ended before it made the file, or after that step
and before the message about it, and a file that somebody has open can still be in the hands
of an audio process that is ending. So the task is lost: the path can have the new file, an
old one or none.

An export that ends in this way because its audio process ended says how that ended, in
`diagnostic` of the task (ADR-0013 item 11). Core takes it from the `proc.ended` of the process
with the last link: pid, exit code, end class, and the dump or why there is none. `lastLogLines` has
what the process printed. Audio prints only while it has no log of its own, so mostly that is
nothing; then it has the last 20 events of the newest log file of this process, at most 64 KiB, and
the audio process that comes after it writes into another file. A task has no diagnosis if core was
away when audio ended, if the new audio process describes itself before the guardian has told of the
end of the old one, or if the export had been cancelled before that. So that the answer to
`task.list` fits into one message, the ended tasks keep at most 256 KiB of these lines together,
those of the newest ends. Nothing begins an export again by itself.

### Records of exports

Core can end at any moment, and audio after it. So that somebody still tells the user how the
export ended and removes what is left of it, each export has a record,
`recovery/exports/<taskId>.json` below the data root (ADR-0013 item 25a,
`crates/utai-core/src/records.rs`):

```text
{"utaiExport":1,"run":{"taskId":"<uuid>","outputPath":"...",...},"stage":"open"}
```

`run` is what `export.run` gets. The record is on the disk before audio is asked for the
export. An export without a record is not begun: `export.start` gets
`STORAGE_CANNOT_WRITE {path, os_error}` with the path of the record. The record goes with the
end of the task, unless there is something left to do. `stage` says what:

| `stage` | What it says | What the next core does |
| --- | --- | --- |
| `"open"` | Nobody has told the user of an end | The export becomes a running task, and the windows hear of it. Audio has it, or it is an export that audio does not have any more, as above |
| `{"cancelled":"page"}`, `"core"` or `"quit"` instead of `"page"` | Nor of this one: the export was cancelled by a window, or by core for one of its two reasons, and there is no new file | The same, but the state is Cancelled, so the end is known |
| `"ended"` | The user knows the end, but the partial file can still be there | It only looks at the partial file. The user hears nothing |

A record is `"ended"` for as long as the look after a cancel takes, and after each end as lost:
somebody can have the partial file, its drive can be away, or an audio process that was only
slow can still make it. The next look that does not find it removes the record. If audio has
told how an export ended before core reads the record of it, the windows hear of that then,
because the core before had not told it.

**The end of the program.** The windows go before core does, so nobody may hear how the exports
end that core cancels then. If one of them ends as failed, or was already ending so, the record
stays with `{"cancelled":"quit"}`, and the next core tells it, with `EXPORT_INTERRUPTED`. If
nobody knows how it ended, the record stays as it is, and the next core finds out what it can.
Of an export that is complete, or that the user has cancelled, there is nothing more to tell.

**What the disk refuses is tried again**, once in a second, until it is done: with a wrong
record the next core would tell of a second end, and call a complete export lost. When core is
asked to end, it waits for that too, for up to half of its time. The same can still happen if
the disk refuses until core is gone, or if core crashes in the milliseconds between the end of a
task, or a cancel that audio has accepted, and the disk.

Core reads the records once, as soon as the journal thread has the lock of the journal. So a
second UtaiEditor with the same data root, which gets no lock and no document, leaves those of
the first one alone. But the lock goes with a core, and an export can outlive it in audio: a
second UtaiEditor that takes the lock before the first one has its next core tells the user that
the export is lost. The same can happen to a core that has lost the lock after a change that
could not be recorded. It still exports and writes records, because an export is the way to save
what it has. None of this harms a file: a partial file that somebody writes stays.

**What a record says is not trusted.** Core takes only one that it can have written: the name
of the file is the id, `outputPath` passes the checks of `export.start`, and the path of the
partial file is the one that core makes from the two. Any other record stays where it is, and
the log says why. So a record can lead core only to a path that ends with
`.<eight digits of its own id>.utai-partial`. There core removes only a plain file with one name
that nobody has open to write: no folder, no link, and no file that has a second name. The
handle that these were read from also removes the file, and nobody can put another one in its
place while it is open. Before core writes a record, it removes in the same way what a write that
did not end has left, `<taskId>.json.utai-partial`, because the write would go into any file that
has this name ([storage.md](storage.md)). If that cannot be removed, the record is not written.

**No thread waits for these files but their own.** `core exports` reads, writes and removes
the records, one after the other. Each look at a partial file has a thread `core partial`,
because the folder is one of the user and can be on a drive that is slow or gone; it holds up
only the end of its own export, for at most 10 s. Where the task needs lines of the log of its audio
process, this thread reads them before it looks, so they are there also if the look never ends.

A start reads the 256 newest files and takes at most 64 records of them, first the ones that
are not `"ended"`. The log says how many it has left for later. For files that other programs
hold it has one second in all, because the record of a new export waits behind the reading;
the next start tries them again. An `"ended"` record goes after 30 days.

If the disk takes longer than 10 s for a record, the export is not begun, but the record can
still come. Core removes it then. If core ends before that, the next one tells that the export
was lost, although it never began.

## Logs and the stand-in

Core logs to `<instance>.<run8>.<n>.jsonl`; [guardian.md](guardian.md) says how the
files are numbered. Event names are `link.stats`, `core.started`,
`core.guardianReady`, `core.sessionAccepted`, `core.sessionRefused`,
`core.sessionEnded`, `core.audioUp`, `core.audioDown`, `core.transportRestored`,
`transport.stopAll`, `core.docOpened`, `core.noDocument`, `core.recover`,
`core.docNotBegun`, `core.docCommitted` (debug), `core.docRefused`, `core.journalNotDone`, `journal.tailCut`,
`journal.damaged`, `journal.replaced`, `journal.notStartedAnew`, `journal.waited`,
`journal.markFailed`, `journal.notReplayed`,
`task.started`, `task.ended`, `core.exportDropped`, `core.exportFile`, `core.forwardFailed`,
`core.fanoutDropped`, `settings.changed`, `settings.setAside`, `settings.refused`, `storage.held`,
`listener.acceptFailed`, `core.shutdown`, `core.exiting`, `core.panic`,
`crash.capture`, `crash.channelFailed`, `crash.panicDump` and `shutdown.level`, plus
received process lifecycle event names.

- `core.audioUp {epoch}`: audio has answered `engine.describe` on this link.
- `core.audioDown {reason, state, frame}`: the link ended, for this reason. `state` is the
  last one that audio told, and `frame` is where the sound was then, or up to about 100 ms
  before the end of a playback. A link that ended before it was described has only this line,
  without these two. If audio stays off, the `code` says why.
- `core.transportRestored {frame, state}`: a new audio process gets this place, `paused` or
  `stopped`.
- `transport.stopAll {stops, state, frame}`: the guardian has told core of a Stop that was new
  to it. `state` and `frame` are the place that it ended, and are missing without one.
- `core.docOpened {revision, setAside}`: the document is there. `setAside` is that of the
  snapshot.
- `core.noDocument {error}`: there is no document. A later try that ends with the same
  error has no line.
- `core.recover {choice}`: what the user chose without a document.
- `core.docNotBegun {error}`: a `new` or a `before` failed, and the old file is as it was.
- `core.docCommitted {revision, op, clientSeq}`: a command is recorded.
- `core.docRefused {revision, replaced, requests, error}`: so many requests got this
  error. `revision` is that of the document that core goes on with, and `replaced` says
  whether that is another one.
- `core.journalNotDone {error}`: core ends, and the job `End` has failed: a change that was
  refused can still be in the journal, or a document that only core had is not on the disk.
  `error` says why. Without it the time was over, and changes that core had taken can have no
  answer.
- `core.exportDropped {kind, path, waited_ms}` (`IPC_PEER_GONE`): the session that asked for this
  export ended while the export waited for audio. `path` is its output file, and `waited_ms` counts
  from `export.start`.
- `core.exportFile {path, os_error}`: the record or the partial file of an export could not be
  read, written or removed. `os_error` is 0 for something that core does not remove. A record
  that is not taken and a log of audio that cannot be read have `why` instead, and a look without a
  thread has `taskId` and `error`.

Program-owned text and field names are
ASCII English. Values in `f` remain UTF-8 (ADR-0013 item 17c). The first event is `core.started`,
including run, instance, pipe names and diagnostic mode. `core.sessionEnded`
is logged only for admitted connections; refused peers have only their
`core.sessionRefused` admission line.

### Reading the logs

A window reads the log files of the installation through core, which reads them
from disk, not from memory, so they outlive a window that crashed (ADR-0013 item
18). The messages and their rules are in [protocol.md](protocol.md); the reading
itself is `utai_log::files::sources` and `utai_log::files::read`
([logs.md](logs.md#reading)). Core reads them on a thread of its own, never on
the dispatcher, where a slow disk or a virus scanner would hold up Play and Stop.
The dispatcher hands a request to that thread and goes on; the thread sends its
answer back as an input of the dispatcher, which alone sends. An answer for a
session that has ended is dropped. Each file is opened for each request and
shared for reading, writing and deletion, so a read never blocks a log that
writes it or a sweep.

A session has at most one log request open. All windows of a shell share its
one connection and so its session: a log page in one window and a request of
another window refuse each other while one is open. A second one gets
`IPC_TIMEOUT` (component core, timeout_ms 0) at once, and a page asks again
later; so does one that finds the thread's
queue, which holds one request for each of the 16 sessions, full. So a session
has one log answer in the making at a time. Its slot is free once the answer is
queued, so a window may ask again before the answer has left the send queue, and
a slow shell can have an answer of each of its windows there; each has at most
`logReadMaxBytes` of lines unless a single line is longer, which leaves room
for `transport.stateChanged` and `doc.changed`. A source that is not the
name of a log file, both offsets at once and an offset behind the end of the
file get -32602 `IPC_FRAME_MALFORMED` (component: the session's role); for a name
no file is touched. A file or folder that cannot be read gets
`STORAGE_CANNOT_READ {path, os_error}`, 2 when the file is gone or is no regular
file, such as a link with the name of a log. Like every read of a file, the log
thread tries a file or folder that another program holds again for up to one
second (ADR-0014 items 10 and 16, [logs.md](logs.md#reading)), while the log
requests of other sessions wait behind it; a request that failed after such a
wait is logged as `storage.held` with `ok` false. Core logs nothing else for a
log request.

One process-wide registry covers the guardian link, every session and every
audio connection attempt. The main thread reports completed closes during
dispatch. At exit it seals connection creation, closes every retained link and
writes missing reports itself. It never joins detached pumps after dispatch stops.

`stand-in-audio.exe` is a test-only, windowless process, never a release
component. It reads `UTAI_RUN_ID` and matching `UTAI_PIPE_AUDIO`, and accepts
`--export-steps <positive integer>` and `--export-step-ms <unsigned integer>`.
Defaults are four steps at 100 ms. Invalid environment or options emits one
stderr line and exits 2, including arguments that are not valid Unicode
(read with `args_os`). A start failure after valid configuration, such as an
occupied pipe name, exits 1. Stdout is unused. It does not connect to guardian.

The library's `start(run, options)` creates the audio listener synchronously
and returns an RAII `Handle`. `received()` preserves describe, load-project, transport,
export and cancellation arrival order; `held_answers_sent()` counts released
held answers as soon as each response is queued, before its state notice.
Requests waiting in the answer channel at disconnect remain in `received()`
in arrival order and are not answered. `set_options` validates timing as
`start` does (positive steps and a representable interval), returns an error
without changing options when invalid, and changes export refusal, failure after the first
step without an error, load-project error, transport holding, load holding, export holding, export timing,
what `engine.describe` answers instead of the state of the stand-in, and the methods that get
no answer. A load that is held keeps every request behind it waiting, too. An export that is held stands before its last
step, tells its progress again and again, and can still be cancelled. `notify` sends
a notice of the caller's choice. `release_held_answers`,
`end_connection` and `stop` control lifetime; stopping
joins the server and export threads. A release covers only commands received
up to the call on its current connection, and a release is consumed by that
connection. Transport commands are answered in arrival order: a command is held
while the hold switch was on at its arrival, is still on, and no release covers
it, and a later command waits behind an earlier held one. Epoch is fixed at
start, default 1.

Only core clients are admitted; another role gets `utai_ipc::malformed` naming
that role. The server finishes and closes each connection before accepting
again, so another core waits in its handshake. Its hello uses the real PID,
creation time and QPC frequency. It stores load-project parameters, answers
apply-edits at block 0 and describes zero counters. As with the real process, the end of a
connection changes nothing: the next core can take over the loaded revision, the transport
and the exports, which go on and tell the core that is there. Unlike it, the stand-in never
holds playback by itself, however long no core comes. Transport
starts stopped at frame 0; play/pause/stop change state, seek changes frame,
setLoop stores the loop, and missing seek/loop fields return accepted false.
Every accepted answer precedes its state-changed notice; held commands act when a
release covers them or the hold switch is turned off, in arrival order, and
answers after disconnect are dropped. Transport changes are
computed on a copy and committed only after the answer is queued. Refused seek
and loop commands produce no state notice.

An export fails without a file if the last load failed, with the error of that
load, or if it was not of the revision that the export names, with
`AUDIO_NO_PROJECT`, as in the real audio process.
Export creates the temporary file, sends configurable frame progress, writes
`utai stand-in export` and the export parameters as two ASCII/JSON lines, then
renames over the output. This placeholder is not audio. Cancellation stops the
export, removes the temporary file and reports cancelled after the cancel
answer. Cancellation is decided under the exports lock. Before its final
cancellation check, export marks itself committing under that lock; cancellation
then returns accepted false, as it does for missing entries. Completed exports
send exactly the configured number of progress notices and finish at the total, if a core is
connected all the time and nothing held them. Stopping the stand-in cancels the exports that run and removes their
temporary files. Unknown requests use the protocol's
method-not-found response.

## Provisional choices and remaining work

Every row below is a candidate, implemented for this minimal integration and
not settled by this implementation.

| Candidate | What will settle it |
| --- | --- |
| Initial/default tempo 120; single tempo at tick 0 and 4/4 meter at bar 0 | Later document and tempo-map integration. |
| The command vocabulary, defaults and validation ranges above | Later command and journal design. |
| f64 half-away-from-zero tick conversion | ADR-0007 rounding decision and timing measurements. |
| wavPlayback parameter names/defaults and splitmix64 UUID layout | Later diagnostic-template interoperability. |
| 256 retained terminal tasks; task updates at the contract's current 10 Hz | Task-service measurements and later retention policy. |
| Stand-in invalid-configuration exit 2; four export steps of 100 ms; epoch 1 | Later test-tool policy. |
| Compile-time `diag` plus `UTAI_DIAG=1`; admitting role test only then | ADR-0013 diagnostic-switch and release policy. |
| One log request open per session; `log.sources` within 512 KiB; a cut line keeps 1,024 bytes; a line of more than 512 KiB + 2 bytes as JSON is cut; one read looks at less than 4 MiB of the file | A run of the log test page in both shells. |
| Guardian retry every 20 ms for 10 seconds | Startup and supervision measurements. |
| 16 sessions with atomic admission | Session-load measurements. |
| clientSeq is logged and has no other effect | Later journal and deduplication design. |
| Full engine.loadProject after each recorded group of edits; no applyEdits | Later engine-edit integration. |
| Permanent audio failure retry 5 seconds; transient 100/250/500/1000 ms; stable reset at 5 seconds | Audio-link recovery measurements. |
| Audio request limit 10 seconds; 1024 requests for transport, and to cancel one export, without an answer | Load, fairness and timeout measurements. |
| Core assigns transport seq globally and retains it across reconnects | Direct shell-to-audio routing decision. |
| A request waits up to 5 seconds for audio, in the first 5 seconds of core until their end; after 30 seconds audio counts as gone | Starts of core and of audio after a crash, measured on slow machines. |
| A project is kept back after two ends of audio in its load | Ends of audio with large and with damaged files. |
| Export defaults to the entire content; temporary sibling naming above; 10 seconds for a record and for a look at a partial file; at a start 64 records of the 256 newest; 30 days for a record that only waits for its partial file | Later export policy; exports to slow drives. |
| Settings: 256 KiB; one try only for 5 seconds after a wait in vain | Waits logged as `storage.held` in the drills. |
| Journal: groups of 1 MiB, lines up to 4 MiB, started anew after 4 MiB or the length of its base; an opening counts for 30 s | Opening times of large real projects. |
| 1024 changes and exports without an answer, or 4 MiB of them; a request waits 10 seconds for the opening; a held journal is opened again after 5 seconds; at a shutdown half of the deadline for the disk | Load and shutdown measurements with slow disks. |
| Panic record and dump followed by process exit 101 | ADR-0013 panic-strategy decision. |

Known gaps: only a test page shows that there is no document or that a file was kept
under another name, and offers `doc.recover`. A document whose
`engine.loadProject` is longer than one message (1 MiB) cannot be played or exported,
because audio gets the whole project at once. Audio does not tell of which document its
project is. If the journal gets another document while no core runs, or if a core ends after
it took one over and before audio let the old one go, the next core takes the project in
audio for an earlier state of its own document, unless its revision is higher. The old one
then sounds until the new project is loaded, and also after that if the load fails. The
requests that waited for the opening are carried out in one turn of the dispatcher, and each
command copies the document: with 10,000 clips the 1024 that may wait would take almost 3 s
without a heartbeat. No page sends commands yet. The contract
snapshot exposes only track ids and names, not kind, clips or mix fields.
`clientSeq` has no effect beyond logging. Transport sequence ownership needs
revisiting if the shell talks directly to audio. No page shows the diagnosis of a task or
opens the folder of its dump, as ADR-0013 item 11 asks for. Notes, lyrics, pitch and the reserved
slots of ADR-0007 item 22 (velocity, per-kind polyphony, controller and automation
lanes, chord, key and section tracks) are absent. Undo and project files remain later
work. Failure runs
(audio link and listener; the guardian's listener likewise) do not report
repeats counted after their last line when the run ends or its code changes;
the per-session counts of notification send errors and fan-out drops lose theirs
when the session ends. Replies dropped because their session ended are not
counted, and `core.sessionEnded` does not carry the end reason. A closing
summary line when a run, its code or a session ends is the candidate follow-up
under ADR-0013's rule that nothing may disappear silently.

The tests wait for engine readiness, task completion, shutdown and the end of a process until it is there; the one long
deadline of `tests/support/peers.rs` is for a hang ([ci.md](ci.md)), and a handshake has as long in a debug build
([protocol.md](protocol.md)). A test of a wait for a file gives the wait its end itself. Transport tests keep
several requests in flight across shell and probe clients, match answers by frame, and measure each
timeout from its send. Process cleanup returns errors; guards panic only when
not already unwinding and otherwise print. Fired watchdogs preserve marked test
folders and are reported without a second panic during unwinding.
