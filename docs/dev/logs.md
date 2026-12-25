# Logs

What every program's logs share: names, data values, levels and shared events, the bounds of a chain of files and of the
folder, and how a window reads them (ADR-0013 items 17a to 18a).
Each program's page lists its own events ([guardian.md](guardian.md), [core.md](core.md), [audio.md](audio.md),
[shell.md](shell.md), [shell-electron.md](shell-electron.md), [report-window.md](report-window.md)). Crash records and dumps lie in `logs/crash` and have their own rules
([crash-capture.md](crash-capture.md#what-stays-in-the-crash-folder)); nothing here touches them.

## Files

All logs of an installation lie in `logs` below the app root:

| Name | Content | Writer |
| --- | --- | --- |
| `<instance>.<run8>.<n>.jsonl` | One JSON event per line | The process itself; for a child that hands over its log on stdout, the guardian |
| `<instance>.<run8>.stdio.<n>.log` | What a child wrote to stdout and stderr, one line per line | The guardian |

`run8` is the first 8 digits of the run id, `n` the index of the file in its chain, from 0, without leading zeros.
`utai_log::files::LogFile` is the only code of the programs that builds or reads these names; the harness has a reader of
its own for its checks, and the log test page takes the index from a name to find the files next to one that is gone. It
refuses every other name, also one whose
instance is a device name of Windows such as `NUL` or `COM1` (ADR-0014 item 14): with an extension such a name may still
open the device.

## Texts of the operating system

Windows writes its messages in the language of the user. They are neither the program's own text, which is English, nor
data, so no log or crash record has them: an error is logged with its number and kind. `std::io::Error` and
`windows::core::Error` put such a text into their `Debug` form as `message: "..."` right behind the error number
(`Os { code: 5, kind: PermissionDenied, message: "..." }`, `Error { code: HRESULT(0x80070005), message: "..." }`), which
then lands in the message of `unwrap()` or `expect()`. `utai_log::without_system_text` takes these fields out at any
depth and leaves every other field `message`, such as the English sentence of an `std::io::Error` that the standard
library makes itself. The guardian, its report process, core, audio and Shell A pass every panic through it, also the report on stderr that
the guardian and Shell A leave to the standard library, and the guardian also the text of every request for a dump.
Shell B's Node-API module (`crates/utai-pipe-node`) passes the text of a panic through it before the text goes into the
error that Shell B logs. The captured lines of a child are data: a text of Windows that a child writes to its stdout or
stderr is not taken out, so the report of the standard library on the stderr of Shell B, in which a panic of the module
also lands, keeps it.

## Data values

The text that a program writes itself, its messages, event names and codes, is English. Data values, such as the name
of a device, a path or the name of a file, stand in a line as they are, in UTF-8: `serde_json` and `JSON.stringify`
do not escape characters beyond ASCII, and nothing else does (ADR-0013 item 17c). The guardian changes a captured line
in three ways (`crates/utai-supervise/src/output.rs`): a line of more than 8 KiB keeps the whole characters of its
first 8 KiB and ` [cut]`, a carriage return in it is written as `\r`, and bytes that are no UTF-8 become U+FFFD and the
line ends in ` [invalid utf-8]`, so a program that writes in the code page of the system, such as 932, loses its
characters beyond ASCII there. PowerShell 5.1 reads a file in the code page of the system unless it is told otherwise,
which turns such a name into other characters; read logs there with `Get-Content -Encoding UTF8` or
`Select-String -Encoding UTF8`.

Shell B changes values before it writes them (`shell/electron/src/plain/log.ts`): the path of a pipe becomes `[pipe]` and
a run id `[run id]`, a text of more than 2,048 characters keeps the first 2,048 and ` [cut]`, and half of a surrogate pair
becomes U+FFFD. In the text of an error a path of the machine and the rest of its line become `[path]`, and an error with a
code is written as its name, its code and the failed call. A name that it could not open therefore does not stand in its
log as the user knows it.

## Captured lines

A line of a stdio file, and of `lastLogLines` in `proc.ended`, has the time at which the guardian read it, the stream and
the text:

```text
2026-12-21T13:20:09.128+09:00 err Failed to open the device.
```

The time is that of the guardian reading the line, not of the child writing it: a child that holds its output in a
buffer writes several lines at once, and they then have the same time or nearly so. The time has the form of `t` in a
JSON line (`utai_log::timestamp`, 29 characters). If the guardian cannot read the clock, the line is written without a
time and begins with `out ` or `err `. `utai_log::without_time` gives a line without its time to a reader that wants only
the stream and the text; a line without a time stays as it is.

faulthandler of a Python worker writes to stderr, so what it writes when the worker dies stands in the worker's stdio
file (ADR-0013 items 3 and 17b). The guardian reads the pipe, so the text is kept also when the worker is gone.

## A line

A line of a JSON log has `t`, `lvl`, `role`, `pid`, `tid`, `run`, `evt`, `msg` and `f`, then `code` and `lost` if there
is something to say. `lvl` is `error`, `warn`, `info` or `debug`; `evt` is `area.pastEvent`, two parts.

A line has at most the contract's `logLineMaxBytes` (`LOG_LINE_MAX_BYTES`, 256 KiB) without its line end; the guardian
reads no longer line of a child's stdout, and the log of the Electron shell takes the same constant. A longer
line keeps everything but `f`, and in `f` each member whose JSON form has more than 4 KiB becomes `{"cutBytes": n}`, `n`
being the bytes of that form; the others stay. So the end of a process keeps its exit code and instance when its
`lastLogLines` are cut. If the line is still too long, all of `f` becomes `{"cutBytes": n}`. If even that is too long, the
line is not written.

A line that is not written, for that reason or because its file cannot be written, does not vanish without a trace:
`Logger` counts it, and the next line that it writes has `"lost": n`. The guardian, core and audio write through
`Logger::log_or_report`, which also reports the first failure once on stderr; for core and audio the guardian keeps that
in their stdio log. Shell A writes a line that its file does not take to stderr instead; it is counted as well.

The harness's log audit refuses a line with another level, an event that does not have two parts, and a line over the
limit, as serde_json writes it again.

## Levels and shared events

| Level | Meaning |
| --- | --- |
| `error` | Something that was asked for did not happen, or the process ends because of it |
| `warn` | Something went wrong, and the program went on |
| `info` | A fact that a report needs |
| `debug` | One line for each edit or message |

An event name is `area.pastEvent` in ASCII and is not renamed without this page and the page of its program. The first
part is the area, not the writer: the shell writes `core.connected`. `role` names the writer.

Events that more than one program writes:

| Event | Level | Writers |
| --- | --- | --- |
| `link.stats` | `info` | Each end of a link, when the link has ended |
| `listener.acceptFailed` | `warn` | The guardian, core and audio |
| `<program>.started`, `.exiting`, `.failed`, `.panic` | On the program's page | Each program that has them |
| `shutdown.level` | `info`; `warn` if Windows refused the level | The guardian, its report process, core and audio, at their start ([guardian.md](guardian.md)) |
| `proc.started`, `proc.ended`, `proc.restarting` | `info`; in core an end with an `error` is `warn` | The guardian, and core for each one that the guardian sends it |

The guardian's line of a `proc.*` event is the record; core's line of the same name is its receipt of the guardian's
notification, logged under the method's name with the notification's fields ([core.md](core.md)). So a start or an end
of another child stands twice in a run, with different fields; of what came before core was ready, the guardian sends
only the last event of each instance.

A cause that repeats is logged at once, then at most once a minute with the count in `repeats`. Never logged: a text of
Windows (see above), audio, and the content of a project.

## A chain of files

Each log writes a chain of files and goes on in the next one before a line would cross `LOG_ROTATION_BYTES` (16 MiB). A
chain keeps its first file, which holds the versions, the devices and the start, and its last three
(`LAST_FILES_KEPT`): at most 64 MiB. When it rolls, a log deletes its oldest file after the first, and only files that it
created itself. A file that another program holds then stays until the sweep deletes its run ([Old runs](#old-runs)).

A later start of an instance in the same run, as after a restart, lists the folder and begins above the highest index
that the chain of its name has there, also where the bound of an earlier start freed lower numbers. So the indexes of a
chain are in the order of time, and each start keeps its own first file and last three. A name that is taken all the
same belongs to a log of the same name that writes at the same time, and the log takes the next free index. A name that
a log is deleting counts as taken until it is gone: Windows refuses to create it with OS error 5. A log passes over at
most four such names (`LAST_FILES_KEPT` and one), because a folder that refuses to create any file gives the same error.

A log file is opened so that other programs may read it, but not write, rename or delete it while it is open. A viewer
that shares everything, as most do, can open it; one that shares reading only cannot, because the log writes. The first
file stays open until the log ends.

## Reading

A window reads the logs through core with `log.sources` and `log.read` ([protocol.md](protocol.md),
[core.md](core.md#reading-the-logs)), which call `utai_log::files::sources` and `utai_log::files::read`. Both take only
what the listing calls a regular file in `logs` itself whose whole name `LogFile` accepts, as the sweep does: a folder or a
link with such a name counts as no file, and `logs/crash` is not listed. `read` takes a name, never a path, and opens the
file shared for reading, writing and deletion, so it never blocks a log or a sweep. `last_events` reads in the same way
the last lines of one process for the diagnosis of a task ([core.md](core.md#exports)): it goes through the files of the
instance from the highest index down and takes the first one whose lines have the `pid`.

Reading a log file has the outcomes and the retries of every read of a file (ADR-0014 items 10 and 16): the lines; a file
that is not there, which core answers with `STORAGE_CANNOT_READ` and OS error 2; or a file or folder that cannot be read.
While another program holds the file or the folder (OS error 5, 32 or 33), the listing and the read are tried again for
up to `utai_storage::PATIENCE`, one second, and then fail with the last error and the wait, which core logs as
`storage.held`.

`sources` gives one entry for each chain, that is for each instance, run and kind; a second start of an instance in the
same run is in the same entry. The entry carries the name of the file with the highest index, how many files the chain
has and their bytes, as the listing gives them. For a file that a log holds open the listing lags behind: the core tests see 0 bytes for
a log that has lines. The chains of the running run come first, then those of the other runs from the newest on; what
does not fit into 512 KiB of JSON is counted in `omitted`.

`read` judges each line, not the window. It collects whole lines forwards from `fromOffset`, or backwards from
`beforeOffset` or from the end of the file, always at least one if there is one, then while their JSON form stays within
`maxBytes`, of which at most 64 KiB counts. A line that is longer than `LOG_LINE_MAX_BYTES`, as zero bytes after a
power loss can be, or whose JSON form alone has more than twice that and two bytes (512 KiB + 2), as a line of control
characters can have, comes as its first 1,024 bytes and ` [cut]`. Every line that our writers make comes whole: its JSON
has no control character unescaped, so its JSON form is at most twice as long. That holds at the end of the file too: no
writer has a line of more than `LOG_LINE_MAX_BYTES` in flight, so more bytes than that after the last line end are damage
and come as such a line. So every answer fits a message, and every read that does not stand at the end moves on. Fewer
bytes after the last line end are no line; `unfinishedBytes` says how many there are, for an offset that core gave.

The work of one read does not grow with the file. A stretch without a line end ends at each multiple of 512 KiB in the
file that lies more than `LOG_LINE_MAX_BYTES` behind the last line end, and every part comes cut as above, so no line is
longer than 768 KiB, and either walk finds each end by looking at less than that and a line. A line after the first is
read only while its length in the file fits the bytes that the answer has left, so besides its first line a read finds
the ends only of lines that fit the answer and of the line that it leaves. One read therefore looks at less than 4 MiB,
also in a file that no writer of ours made, such as one copied in by hand.

`read` lists the folder before it opens the file and names the file of the chain with the next higher index as `next`
only when it has read the file to its end. A log never writes a file again once it has made the next one, and a later
start of the instance in the run begins above the highest index of the chain ([A chain of files](#a-chain-of-files)), so
the order of the indexes is that of time, and a page that follows `next` loses no line and reaches the start that is
running.

A page can fall behind the bound of a chain, as in a flood, and then asks for a file that is gone (`STORAGE_CANNOT_READ`
with OS error 2). The log test page (`ui/src/bridge/logFollower.ts`) then lists the folder, walks from the chain's file
with the highest index down through `previous` with reads that ask for no line, and goes on in the next file that is
there, forwards or backwards. The page says that lines before a line are gone by one rule, whichever way it came to the
lines: at the first line of a file whose index is not next to that of the file of the line before it, or, at the start
of the chain, of a file other than file 0. The ring makes such holes before a page comes, as `previous` and `next` name
the nearest file that is there. A file that went while the page had read only part of it leaves a gap that the indexes
do not show, so the page marks the line after it as well.

## Old runs

The guardian deletes the logs of old runs once, when it starts: after `guardian.started` and `crash.capture`, before it
reads its plan and starts any child. It starts first, makes the folder, and is there also when core ends at each start. It
is `utai_log::files::sweep` with `Limits::RUNS`.

The unit is a run, never a file, so that a run that stays is whole. From the newest run at or before now to the oldest,
then the runs whose time lies ahead of now, the nearest first:

1. A run that is still going stays and does not count.
2. The newest run that has ended stays, however old and large it is, and does not count either. It is the one a user
   is asked for. If its time lies ahead of now, the newest run that has ended at or before now stays in the same way.
3. Any other run stays while its newest file is at most **30 days** old and all runs that count fit into **256 MiB**. A
   run that does not fit goes, and the walk goes on with the next one, which may fit.

The time of a file is its last write, as the listing gives it. After a power loss no handle was closed, and Windows may
not have written the time of the last write ("The only guarantee about a file time stamp is that the file time is
correctly reflected when the handle that makes the change is closed", Microsoft, "File Times"): it can then be as old as
the last flush of the file. The time of creation would not help: in a file that is written in place it is never the
later one, and a copy of the app root sets it to the time of the copy and keeps the last write.

A time ahead of now counts as no age: the clock was wrong when the file was written or is wrong now. Such a time says
nothing about which run came last, so the newest run at or before now keeps its place in rule 2 beside the newest by
time, which may lie only seconds ahead after a step of the clock. The runs ahead come last in the walk, so that one that
lies far ahead does not take the size from the runs of the last days.

The numbers are decided by the project and may be changed by the owner. 30 days cost a heavy user about 100 MB; the size
matters only after a flood.

### What shows that a run is still going

Every log holds its first file and the one that it writes, and does not share their deletion. So the sweep opens every
file of a run for deletion before it deletes one:

| Answer | Meaning | What the sweep does |
| --- | --- | --- |
| Opened | Nobody holds it without sharing its deletion | Looks at the next file |
| OS error 2 | The file is gone: another guardian was faster | Looks at the next file |
| OS error 32 | A program holds it: a log that is still written, or a viewer that holds an old file | Keeps the run; counts it as `inUse` |
| Any other error | The file cannot be judged | Keeps the run; reports the file in `skipped` |

The first file matters when the chain of a running log rolls between the listing of the folder and this look: the listing
does not know the new file, and the one that was written at the listing is closed now. Run ids are random and never come
again, so a run that has ended cannot come back to life. This works between two guardians on one app root, whichever way
ADR-0002 decides about a second one, and needs no lock file and no clean exit.

A file that cannot be deleted stays and is reported in `skipped`; a file that is gone at its deletion is no failure.

A file whose deletion has begun gives OS error 5 for as long as a program still holds it. On NTFS that is a moment;
on a file system without POSIX deletion, such as FAT32 or exFAT, it lasts while a viewer that shares deletion holds the
file. The sweep then keeps the run and reports the file in `skipped`, at its own deletion too, although the file goes: it
errs on the side of keeping.

### What is not touched

Only regular files in `logs` itself whose whole name `LogFile` accepts. A folder or a link with such a name is neither
entered nor deleted, and nothing is deleted recursively: `logs/crash` and every other name stay. Of the reparse points
only those that stand for another name, links and junctions (`IsReparseTagNameSurrogate`), are refused. Another one,
such as the placeholder of a file that a cloud service like OneDrive syncs, leaves a file a file: the look opens it
itself (`FILE_FLAG_OPEN_REPARSE_POINT`) and reads nothing, so it does not fetch the content, and the file goes with its
run. This was tried with a reparse point of a third party, not with a cloud service.

It is decided that the sweep refuses a `logs` folder that is itself a link or a junction, as the crash folder does
([crash-capture.md](crash-capture.md#what-stays-in-the-crash-folder)): nothing in it is looked at or deleted, and
`logs.swept` says so at `warn`. The files then lie in a place that other app roots or programs may share and whose limits
no start of one app root knows. The chains still roll there, so each stays within its bound, but the runs of the past
stay until someone deletes them. If two app roots lead to one folder all the same, as through a link above `logs`, their
runs are swept as one set: the limits hold for both together, and the newest runs that have ended keep the places of
rule 2 for both.

### `logs.swept`

One line at each start, also when nothing was deleted, so that the sizes in users' logs check the numbers above:
`deletedRuns`, `deletedFiles`, `deletedBytes`, `keptRuns`, `keptBytes` (all runs that stay, those that do not count
included), `inUse`, `skipped` (how many files), `firstSkipped` (`name` and `osError`, or null) and `elapsedMs`. It is
`warn` if a file was skipped, and also if the folder could not be listed; then only `osError` and `elapsedMs` are there and
nothing was deleted. If the folder is a link, it is `warn` with only `folderIsLink` (true) and `elapsedMs`. The start goes
on in every case.

The sweep opens every file in the folder once to look at it, also those of the runs that stay, and that is most of its
cost. A debug build of the tests on one machine took about 80 ms for 2,100 files that all stay (thirty days of light use),
about 0.4 s for 10,500, and about 1.4 s to look at and delete 10,500. A normal start deletes one or two runs.

### The worst case

A run of today's programs has seven chains: the events of the guardian, and the events and the text of core, the audio
process and the shell. A chain has at most 64 MiB, so a run in which every program floods its logs has 448 MiB. On disk
there can then be:

- 256 MiB of older runs that count;
- the newest run that has ended, which never counts: after a fault that floods the logs, up to 448 MiB, and as much
  again for the newest at or before now if a run lies ahead of the clock;
- the run that is going, up to 448 MiB, and the same for each other guardian that runs on the same app root;
- for each second start of an instance in a run, one more chain;
- files that another program held when their log or the sweep wanted to delete them.

About 1.1 GiB with one guardian and a clock that was right. Without a flood a heavy day is about 3 MB.
