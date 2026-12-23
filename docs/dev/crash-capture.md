# Crash capture

A crashed process of ours should leave a dump and a readable record (ADR-0013). Inside the process, a crash callback asks
the guardian's dump server (minidumper) for the dump. A fast-fail runs no code in the process, so it leaves no dump, and
the record says so. Windows Error Reporting is not invoked for our processes (ADR-0027). This page describes the parts
that exist so far.

## Shared formats

`crates/utai-crash-format` holds everything that the processes and the guardian must agree on byte for byte. It has no
dependency, no `unsafe` code and no call to Windows. The tables with the offsets stand in the documentation of its source
files, and `tests/crash_format_vectors.rs` holds fixed bytes for each layout.

The guardian lies outside the folder of a version, so guardian and programs can come from different builds. Therefore the
layouts are a stable contract: new fields are only added at the end, a reader accepts a message that is longer than it
knows, and the version number changes only with the meaning of an existing field. A reader refuses another version. The
other direction holds as well: a field that was added later is optional for a reader, because the message can come from an
older build.

| Part | Where | Content |
| --- | --- | --- |
| Announcement | `announce.rs` | Who asks the dump server: pid, start time, thread, exception code, trigger, time of the request and, for a panic, its text |
| Frame | `frame.rs` | The announcement and minidumper's crash request, sent in one call: 76 bytes for a crash |
| File names | `name.rs` | The names of the files of one crash, below |
| Dump reader | `dump.rs` | The pid, the thread and code of the exception and all threads of a dump |
| Trigger and absence | `outcome.rs` | What asked for a dump and why one is missing, with the names of the contract |

`PANIC_DUMP_CODE` (0x20550020) is the exception code of a dump that a panic asked for. `PANIC_DUMPS_MAX` (4, provisional)
limits those dumps for each process; the dump of a crash is never refused for it. `SOCKET_PATH_MAX_BYTES` (107) is the
longest path that minidumper takes for the server's socket.

### Files of one crash

All files of one crash lie in `logs/crash` and share the name `<instance>-<YYYYMMDDTHHMMSSmmmZ>-<pid>`, for example
`core-20261221T060158730Z-9332`. The time is that of the request, in UTC.

| Suffix | File |
| --- | --- |
| `.dmp` | The dump |
| `.json` | The guardian's record of the crash |
| `.part` | Added to the name of a file while it is written. A file without it is whole |

A name is read from the right, because an instance may hold a `-`. A file whose name is not exactly in this form is not
ours. Nobody replaces the file of another crash: a writer that finds its name taken moves on by one millisecond.

### The dump reader

`read_dump` tells the guardian whose dump the server wrote, and the tests whether a dump is whole. It checks each place
that the file names before it reads it. It refuses a file that is cut anywhere inside its header, its streams, the stacks
and registers of its threads or the memory it lists, one of more than 4 GiB, and one whose numbers cannot be true. A dump
without an exception, a pid or a thread list is not refused; those facts are then absent.

## The client in each process

`crates/utai-crash` is the part inside a process. Its `start` is the first call in `main` and does this, in this order:

1. It sets the error mode to 0x8003 (`SEM_FAILCRITICALERRORS`, `SEM_NOGPFAULTERRORBOX`, `SEM_NOOPENFILEERRORBOX`), as a
   whole value and not in addition to what the parent handed down. If something in the process takes away the second flag
   later, the guardian [puts it back](#the-error-mode-of-the-whole-job).
2. It attaches the callback with crash-handler.
3. It connects to the guardian's dump server, whose path is in `UTAI_CRASH_SOCKET`. A process without that variable has no
   server.

`start` never fails. It returns a `StartReport`, whose `fields` are those of the event `crash.capture` in every process:
`inheritedErrorMode`, `errorMode`, `handler`, `channel` and `leavesDumps`. The event is a warning when `complete` is
false, that is, when something that was asked for is missing. `leavesDumps` says in one word whether a crash that reaches
the callback would leave a dump.

A process that was given a server and could not connect also logs `crash.channelFailed`, one error, and runs on. The code
is `CRASH_CHANNEL_PATH_TOO_LONG` for a path that is longer than minidumper takes, and `CRASH_CHANNEL_FAILED` with the
call that failed otherwise; `Channel::error` makes it for every process. After a refused connection a crash or a panic
tries again; a path that can name no socket is not tried again. A process without a server logs no error.

| Program | `crash.capture` | A panic ends with |
| --- | --- | --- |
| `UtaiEditor.exe`, the guardian | After `guardian.started` | What the standard library does |
| `UtaiEditor.exe --report` | After `report.started` | Exit code 101 ([report-window.md](report-window.md)) |
| `utai-core` | After `core.started` | Exit code 101 ([core.md](core.md)) |
| `audio` | After `audio.started` | An error in a recoverable region, the end of the connection on one of its two threads, exit code 101 elsewhere ([audio.md](audio.md)) |
| `utai-ui` of shell A | After `shell.policies` | What the standard library does ([shell.md](shell.md)) |
| `test-child` | On stderr, only when something is missing | What the standard library does ([below](#the-test-child)) |

The guardian gives no socket, because it writes the dumps of the others and has nobody to write its own: its `leavesDumps`
is false, and `guardian.panic` always says `noChannel`.

Nothing that the WebView2 loader does was seen to change this. It was measured in a test program that calls `start` and
then makes the environment of runtime 158 as shell A does, which loads `EmbeddedBrowserWebView.dll` and starts no
process. Afterwards the error mode, the unhandled exception filter and the handlers of the C runtime were the same, and
each kind of crash of the table below made the same request and ended with the same code as without the loader. What a
controller and a window add in the shell itself is not measured.

### In a crash

The callback sets the error mode again, because a library in the process may have changed it. Then it sends the frame with
the announcement over the waiting connection and waits for the server's answer. Then it leaves the crash to Windows,
whatever the answer was; `on_crash` in `src/handler.rs` is the one place that decides this. So a process ends with the
same code as without the client:

| Crash | Trigger of test-child | Exit code | Exception code of the dump |
| --- | --- | --- | --- |
| Access violation | `accessViolation` | 0xC0000005 | the same |
| Stack overflow | `stackOverflow`, `stackOverflow --thread` | 0xC00000FD | the same |
| Heap corruption | `heapCorruption` | 0xC0000374 | the same |
| `abort` of the C runtime | `abort` | 0xC0000409 | 0x40000015 |
| Pure virtual call | `purecall` | 0xC0000409 | 0xC0000025 |
| Invalid parameter of the C runtime | `invalidParameter` | 0xC0000409 | 0xC000000D |
| Exception with the code of C++ that nothing handles | `cppException` | 0xE06D7363 | the same |
| `throw;` of C++ without an exception to throw again | `cppException --rethrow` | 0xC0000409 | 0xE06D7363 |
| C++ exception with a type on a thread where nothing catches it | `cppException --thread` | 0xC0000409 | 0xE06D7363 |
| Fast-fail, also `std::process::abort` | `fastFail`, `rustAbort` | 0xC0000409 | no callback, so no dump |

Whether an exception that compiled C++ throws leaves a dump depends on the thread. The first Rust frame that catches
panics, for example the start of `main` or of a thread of the standard library, ends the process with a fast-fail, which
leaves no dump (measured: no request in 20 of 20 runs). A thread that native code started has no such frame. There the
callback runs and asks for a dump, and then the C runtime ends the process.

| Limit | Value | Meaning |
| --- | --- | --- |
| `DUMP_WAIT_MS` | 5000 ms | For the whole request, with every new try. It is shorter than `heartbeatTimeoutMs`, the limit for a process that hangs |
| `CONNECT_WAIT_MS` | 250 ms | How long a refused connection is tried again, every 10 ms. The server has to be back within this time |

A connection that breaks is replaced once and the same frame is sent again, because the server restarted. The new try
comes after a pause of 10 ms, because a server that ends closes its connections before it stops to listen. After a time
limit nothing is sent again, because the server has the request and may still write the dump. A connection serves one
request and is closed after a time limit: otherwise a later request would read the late answer of the earlier one.
"Acknowledged" means that the server dealt with the request, not that there is a dump.

Windows now and then does not wake a `recv` on such a socket when the other end closes in the moment in which the wait
begins (measured: 1 to 2 of 100). A wait that had lasted 5 ms was always woken. A process whose server ends in that
moment waits for the whole limit and leaves no dump.

A second thread that crashes meanwhile does not wait for the first one, because crash-handler takes its handlers away
before it calls the callback. Windows ends the process at once with the code of the second crash, and the request of the
first one gets no answer. When two threads crash in the same moment, now and then no request reaches the server at all
(measured: 15 of 240).

Only for `abort` of the C runtime crash-handler leaves its handlers in place. A second thread then waits for the lock that
crash-handler holds during the callback. But a fault in the callback itself waits for that lock too, which its own thread
holds: such a process does not end by itself, and it has a dump of its crash only if the server wrote one before the
fault. If the stuck thread is the one that sends the heartbeats, or its crash request was accepted, the guardian reports
it as one that hangs ([guardian.md](guardian.md)). It also dumps it from outside unless the request was accepted. If
another thread goes on beating and no request was accepted, nobody notices. A process whose request was accepted is
ended by the guardian once the server writes no dump of it any more, in every role (ADR-0013 item 27, "The dump of a
process that hangs" below); its end keeps the class `nativeCrash`. Only a process that is watched can be found to hang.
The plans of the application say of the shell that it does not connect, so a shell is not watched and not ended.

The callback allocates nothing, takes no lock of ours, formats nothing and logs nothing. The head of `src/handler.rs`
lists the functions of Windows that it calls, and which of them use the heap of the process. A test measures the stack
that it needs, with everything below our own frames: at most 6 KB in a debug build and 4 KB in a release build. The main
thread and the threads of the standard library keep 20 KB back for a stack overflow. Windows gives nothing to a thread
that native code starts, so `on_thread` in `src/handler.rs` gives it the same reserve: Windows calls that function on a
new thread before the thread's own function.

Without the reserve about 7 KB are left on such a thread. Windows puts the state of the processor there before it calls
anybody, and its size depends on the processor. On the developer machine the callback then had 2 KB to spare, and at
times less than 1 KB when it had to connect first (measured in a debug build). When it has not enough, the thread
overflows a second time, and the process ends with 0xC0000005 and without a dump, as it did on a machine of the CI. With
the reserve 10 KB are to spare. Some threads still have none:

- one that is older than the module that holds the client;
- one that was made to start without a call to the modules of the process (`THREAD_CREATE_FLAGS_SKIP_THREAD_ATTACH`);
- a thread while it runs a fiber, which has a stack of its own;
- one that starts while Windows has almost no memory left to give.

### In a panic

`report_panics` installs the panic hook of a process. The hook runs on the thread that panicked, before its stack unwinds:

1. It hands the record to the log of the process: the event `<role>.panic` with `message`, `location`, `thread` and
   `dump`. This comes first, so that it is there whatever happens then.
2. If `dump` is `asked`, it asks for a dump with the text of the panic and `PANIC_DUMP_CODE`, waits at most `DUMP_WAIT_MS`
   and logs `crash.panicDump` with `outcome` and `ms`.
3. It ends the process, returns, or calls the hook that was there before, as the process chose. It does not end the
   process for a panic in a recoverable region.

The request has a connection of its own, so the waiting connection stays for a crash. The hook does not use
crash-handler's `simulate_exception`, which would run the callback.

The other threads run on while the hook waits, and the end of the process would take the dump away. So core and audio,
when their work ends in that time, wait for the hook. A panic that ends the process still ends it, with 101
(`RUST_PANIC_EXIT`), which is a crash ([guardian.md](guardian.md)). Shell A does not wait: if its main window closes in
that time, the dump is lost.

`report_cleaned_panics` is `report_panics` for a process that keeps something out of the texts. The guardian, its report
process, core, audio and Shell A take the text of Windows out with `utai_log::without_system_text`: it is in the language of the user,
so it is neither in their logs nor in the announcement. With `AfterPanic::PreviousHook`, as in the guardian and Shell A,
a text that the cleaning changed does not go to the hook that was there before, which would print it as it is: the hook
writes the report of the standard library itself to stderr, with the cleaned text. As the standard hook, it asks
`RUST_BACKTRACE` alone for a backtrace (`RUST_LIB_BACKTRACE` does not count), and without one it writes the note on how
to get one with its first report. The frames come from `std::backtrace::Backtrace` and can differ in detail from those
of the standard hook. The guardian cleans the text of every announcement the same way
before it logs `crash.dumpRequested` or writes a record, because a process that is not ours sends it as it is.

| `dump` | Meaning |
| --- | --- |
| `asked` | The hook asks for a dump |
| `recoverable` | The panic is in a region of `recoverable`, which turns it into an error |
| `alreadyAsked` | The hook runs a second time for a panic that ends the process, and asked the first time |
| `limitReached` | The process asked `PANIC_DUMPS_MAX` times |
| `noChannel` | The process has no dump server |

A panic that cannot unwind, for example out of an `extern "system"` function, calls the hook twice, with the text of the
core library the second time. Only one of the two calls asks. It is the second one when the first was in a recoverable
region, because the process ends and nobody gets an error.

One case is told wrong: `resume_unwind` raises a panic without calling the hook. When such a panic cannot unwind and the
thread asked for a dump of an older one that was caught, the only call of the hook says `alreadyAsked`, and the panic
that ends the process leaves no dump.

What ends the process after such a panic is seen on its own. The standard library uses a fast-fail, which leaves no dump:
that of the panic is the only one. A panic that leaves a `drop` while the stack unwinds ends in the `abort` of the C
runtime, which is a crash like any other: each of the two panics asks for a dump, and so does the crash.

`recoverable` is `catch_unwind` with this mark. It counts for the thread only: a thread that is started inside a region is
not in it. Other uses of `catch_unwind` mark nothing.

### Tests

The tests use minidumper's own server, with answers that each test chooses: a dump, none, a late answer, or an end without
an answer. `tests/crash_client.rs` and `tests/panics.rs` start themselves again as a child that crashes or panics. Such a
child sets the error mode before anything else, with `start` or without it, so that it leaves no report of Windows on a
developer's machine. A child that corrupts its heap is a fresh copy of the program, because Windows changes the heap of a
program that did so three times in an hour. The build script links the test programs of the package like the shipped ones
([building.md](building.md)) and changes nothing for a program that uses the crate.

A socket's path has at most 107 bytes. The tests put theirs into the temporary folder and into the target folder of cargo
and say so when one is too long.

## The dump server in the guardian

`crates/utai-guardian/src/crash` runs minidumper's server on a thread of its own. The socket is
`<data root>\temp\c-<run8>.sock`. Its path may have 107 bytes of UTF-8 and need not be ASCII. If the path is longer
(`CRASH_CHANNEL_PATH_TOO_LONG`) or the server cannot be started (`CRASH_CHANNEL_FAILED`), the run goes on without dumps.
Every child gets the path in `UTAI_CRASH_SOCKET` while a server listens, and no such variable otherwise; `crashChannel` in
its `proc.started` says which.

When it starts, the guardian removes the sockets of guardians that did not end in order. It knows them by the name and by
the refused connection. A socket that somebody listens on belongs to another guardian with the same data folder. That one
is left alone and reported as `crash.liveSocket`. One that cannot be checked or removed is reported as
`crash.socketStays`.

### Who gets a dump

A client sends its announcement and the request in one call, but minidumper hands over only the announcement. It asks for a
file without saying for whom, and then writes the dump of the process that the request names. So the guardian checks twice:

1. When the announcement comes, the process must run, have the announced start time and be in the guardian's job. The
   guardian holds its handle until the dump is finished, so that Windows gives the pid to no other process meanwhile. A
   process has `PANIC_DUMPS_MAX` dumps for panics; a crash is never refused for that.
2. When the dump is finished, `read_dump` says whose it is. Only a dump of an announced process and its thread gets a name.

A request without an accepted announcement is refused before anything is written, unless another process waits for its
dump in that moment. Then minidumper writes a `.part`, and the second check deletes it.

The name in the file, `role` and `instance` are those of the child that the guardian started. Another process in the job,
such as a grandchild, is `unknown`.

The dump is written as `<name>.dmp.part`, flushed to the disk, read again and renamed to `<name>.dmp`, all before the
answer to the client. A dump that failed or cannot be read is deleted. Only when the renaming fails, or when the record of
its process is already written, does the whole dump stay as `.part` until the next start.

A dump that fails does not say whose it was. When several processes ask at once, `crash.dumpFailed` therefore names all
that waited. Whoever of them gets no dump afterwards has failed. An announcement whose request has not come after 60 s
(`REQUEST_WITHIN`) no longer counts.

| `reason` of `crash.requestRefused` | Meaning |
| --- | --- |
| `malformed` | The announcement cannot be read |
| `unknownProcess` | No running process has the announced pid and start time, or the check failed (`detail`) |
| `processEnded` | The child ended before the server read its announcement, and its `proc.ended` is not written yet |
| `notInJob` | The process does not belong to this guardian |
| `panicLimit` | The process had its dumps for panics |
| `notAnnounced` | The request came without an announcement, or for another process or thread than the announced one |

### The record

`<name>.json` says what is known about one crash. It is the `DumpMetadata` of the contract ([protocol.md](protocol.md)).
A dump and its record have the same name. A record without a dump has the time of the request in its name or, without a
request, that of the end.

These get a record:

- every request that the check found to be that of a process of this guardian, whether it left a dump, failed or was
  refused;
- every end with a crash code ([guardian.md](guardian.md)), 101 of a panic among them, that no request belongs to;
- every [dump of a process that hangs](#the-dump-of-a-process-that-hangs), whether it was written or not.

Any other end gets none, an `errorExit` among them. A request with a wrong start time is in the record of the child that
has the announced pid. A request that names neither a child nor another process of the job is only in the log. A process
can ask without end, so only 16 of its refused requests get a record (`REFUSED_MAX`).

The guardian writes the records of a child when it has ended, so that its exit code and its last lines are in them. A
dump that is still being written gets two more seconds. A child that runs on after a panic would make its record wait for
days, so that one is written 5 seconds after the request (`LIVES_ON`), without an end. If the guardian itself is ended
before that, the next start writes a record with what the dump tells, and the text of the panic is only in the log. Nobody
waits for the end of an `unknown` process, so each of its requests gets its record when the server is done with it. The
dump of a process that hangs gets its record when it is over, without an end if the process still runs then, and with
the end otherwise.

`proc.ended` has `noDumpReason` if the process ended with a crash that left no dump. The request that belongs to an end is
that of the crash callback. Without one it is a panic of the last seconds, but only if the exit code can be that of a
panic: not 0, and of the crash codes only 101 and that of a fast-fail. Any other crash is one of its own.

`dumpPath` in `proc.ended` is the dump of the crash callback or, without one, the last dump of a panic. That panic can be
days older than the end, so `dumpPath` can stand beside a `noDumpReason`, and in the line of a process that ended in
order. The dumps of a hang are not in `proc.ended`: `crash.dumpWritten` and their records tell of them.

`reason.rs` chooses the reason, and does nothing else:

| What is known | `noDumpReason` |
| --- | --- |
| The request was refused | `refused`, with the `reason` above in `noDumpDetail` |
| The request was accepted and is still open, the server read it after the end (`processEnded`), or its dump failed after the process had ended | `interrupted` |
| The dump of a process that hangs was stopped: by its limit, by the end of the process, or for a process that asked for its own dump | `interrupted`, and `noDumpDetail` tells which |
| The dump failed while the process was there | `writeFailed`, with the call and its error in `noDumpDetail`, and `for one of <n> requests` if nothing says whose dump it was |
| No request, and the code is one of the loader | `notStarted` |
| No request, another crash code, and a server listened | `notRequested` |
| The same without a server | `noChannel` |

The codes of the loader are 0xC000007B, 0xC000012F, 0xC0000135, 0xC0000138, 0xC0000139 and 0xC0000142 (each measured with
a DLL that is made for it). There was no server when the child got no path at its start, and when the server was away in
the last second before the end: a client that finds nobody gives up after 250 ms, and then the process ends.

The guardian cannot tell which process sent a request without an announcement, or one that names another process. The
sender's own crash then has the reason `notRequested`. So has a child that waited in vain while the server wrote the dump of
another process, if the server reads its announcement only after its record is written. Then only `crash.requestRefused`
with its pid tells of it, as a rule with `unknownProcess`, because the guardian lets go of a child once its end is
written.

A record is written as `.part`, flushed and renamed. If that fails, `crash.recordFailed` says why, and `proc.ended` is
written all the same.

### What stays in the crash folder

A crash is kept for 30 days, and all crashes together may take 64 MiB (`KEPT_TIME` and `KEPT_BYTES` in `retention.rs`,
both provisional). The oldest one goes first, with all its files. Its age is the time in its name. The newest one never
goes for its size. The guardian looks when it starts and each time a process that left a crash has ended and has its
records; for an `unknown` process, when its records are written. These stay in any case and do not count for the size:

- the crashes of a process of which more can come: it still runs, or one of its records is still to be written;
- a crash with a `.part`, which may still be written.

A dump that somebody has open stays with its record until the guardian looks again. No other crash goes in its place.

Before that, a start finishes what an earlier run left:

| File | What the start does |
| --- | --- |
| `.dmp.part` of more than 30 days, and `.json.part` | It is removed |
| Any other `.dmp.part` that `read_dump` accepts | It gets its name, or a name with `unknown` if it shows another process than its name says |
| One that `read_dump` does not accept | It is removed |
| One that Windows cannot open now | It stays for the next start |
| A dump without a record | It gets one with what the dump tells: the role is `unknown`, and nothing says how the process ended |
| A record that says that there is no dump, beside a `.dmp.part` of the same process | It names the dump, and then the dump gets its name. If the record cannot be changed now, both stay for the next start |

Each dump that was finished is reported once as `crash.previousDump`.

The guardian removes only regular files that lie in the folder itself and have exactly one of the names above. It neither
follows nor removes a link. In two cases it removes and finishes nothing in the whole run:

- The folder or `logs` is a link. The start says so with `crash.folderIsLink`.
- Another guardian used the same data folder at the start (`crash.liveSocket`), or a socket there could not be checked
  (`crash.socketStays`). A guardian without a socket, or one whose server is away in that moment, is not seen.

An error does not stop anything.

### The dump of a process that hangs

A process that hangs cannot ask for its dump, so the guardian writes it from outside (`crash/outside.rs`), right after
`proc.hang` ([guardian.md](guardian.md)). A process gets at most `PANIC_DUMPS_MAX` such dumps; after that a hang has only
its line. A process whose crash request was accepted gets none: its own dump shows more, and its heartbeats no longer
count.

The dump is either that of a snapshot or that of the process itself (a live dump), with the same content. When it has its
turn (below), the guardian chooses by the private bytes of the process and the commit headroom of the machine (the
commit limit less the committed bytes, `K32GetPerformanceInfo`):

| What is known | Dump | `dumpReason` |
| --- | --- | --- |
| The process has 256 MiB (`LIVE_DUMP_FROM_BYTES`) or more | live | `privateBytes` |
| The headroom is less than twice the private bytes and 1 GiB (`SNAPSHOT_RESERVE_BYTES`) | live | `headroom` |
| One of the two cannot be read | live | `unknown` |
| Anything else | snapshot | `small` |

Measured with a small test process (6 threads) on one machine: a snapshot stops the process about 39 ms per GiB of its
private memory (10.6 ms at 256 MiB, 82 ms at 2 GiB) and commits that memory once more until the dump is written; a live
dump stopped it 6 to 7 ms at every size and committed nothing. What hurts is the commit: a clone of a large process on a
machine near its commit limit can make an allocation of the audio process or a shell fail. How long a live dump stops a
real core or audio process, with many threads, has not been measured yet. `crash.dumpWritten` and `crash.dumpFailed`
have `dumpKind` (`snapshot` or `live`), `dumpReason`, and `privateBytes` and `commitHeadroom` as far as they could be
read; a dump that never had its turn has none of them.

`Process::write_dump` takes a snapshot of the process (`PssCaptureSnapshot`): a clone of its memory, its threads with
their registers, and its handles with their names, which show who holds a lock. A thread that waits in a synchronous read
of a pipe holds up neither the snapshot (measured: about 10 ms) nor the live dump (a test of `utai-supervise` for each,
whose child reads the registers of its threads until they stand in `NtReadFile`).
`MiniDumpWriteDump` then writes the stacks, the thread information (times and start addresses), the handle data and the
unloaded modules of the snapshot. The process stands still only while the snapshot is taken. A live dump, and the dump
of a snapshot that Windows does not give, is written by the same call from the process itself, which can hold all its
threads until it is done. In the second case `crash.dumpWritten`, or `crash.dumpFailed` if that dump fails or is stopped, has
`snapshotFailed` with the call and the Windows error, and the `noDumpDetail` of a record says it as well. Until the dump
of a snapshot is written, the clone is one more process in the job: `diag.jobMembers` lists it, with the image of the
process that hangs, and the [error mode](#the-error-mode-of-the-whole-job) pass leaves out what fails meanwhile.

The dump is written on a thread of its own, so a disk that does not answer while it is written holds up no other process.
The thread logs nothing. The loop gives the dump its name, writes its record and logs what became of it, as it writes the
records of crashes, so a disk that stops answering just then holds up the loop. The dump has the usual names, with the
time at which the process was found to hang, and it is written as `.part` and named like the dump of a crash. The thread
removes a `.part` that does not become a whole dump, also when the writer panics. `crash.dumpWritten` or
`crash.dumpFailed` tell of it with `trigger` `hangWatchdog`.

A dump has `DUMP_WAIT_MS` (5 s), counted in looks of the loop like every silence. Then the loop asks it to stop, which
reaches a dump that computes at the next question of DbgHelp, and at each look it has `CancelSynchronousIo` called for the
thread, which ends a dump that waits for its file. Every failure after that counts as the stop. If there is still no
result one second later, the dump is `interrupted` with a `noDumpDetail` that ends in "it did not stop when it was asked
to", and the thread is left to itself. What it finishes after that stays as `.part` until the next start. If that thread
has the turn (below), DbgHelp may never be free again: until the thread gives the turn back, every other dump fails at
once with `CRASH_DUMP_FAILED` and the Windows error 170, the dumps that processes ask for as well, which then get
`writeFailed`.

Each of these calls has a thread of its own, because `CancelSynchronousIo` may never return. Its documentation says that
it does not wait, but it returns only once it finds the thread of the dump in no file operation. So it waits for an
operation that no cancel can end, such as a flush, for one that began just as the call came, and for the next one if that
begins at once (measured on Windows 11, where `CancelIoEx` for the handle did the same). If the loop made the call, it
would look after no process meanwhile. The end of the operation lets the call return, and mostly another cancel does. The
thread of the dump waits for the cancels that are under way before it gives the turn back and when it is done with its
file. It is in no file operation then, so they return. A dump that is given up while a cancel is still under way counts as
one that waited for its file.

DbgHelp does one thing at a time, so the two kinds of dumps take turns (`crash/turns.rs`). The panic hook of the standard
library is a third user, but only with `RUST_BACKTRACE`, when it writes the backtrace of a panic; it does not take a turn.

- A dump that a process asked for goes first, because the process stands still until it has it. The server asks a dump of
  a hang that is being written to stop and waits at most `TURN_LIMIT` (3 s) for it. Its file operations are then
  cancelled only while it still has the turn: once it has given the turn back, it flushes and reads its file
  undisturbed, and only its limit stops that. A dump that the request stopped is `interrupted`. If it does not end in
  time, the request fails with `CRASH_DUMP_FAILED` and the Windows error 1460, and the process gets `writeFailed`. The
  wait is part of the `DUMP_LIMIT` of the dump that waits.
- The dump of a hang waits while the server writes a dump or waits for its turn. Its limit goes on meanwhile. If the limit
  comes first, the dump never began: it is `interrupted`, and its detail says that it waited for its turn.
- A process that crashes while it is being dumped for its hang therefore has the dump of its crash. That of the hang is
  `interrupted`.

What follows a dump is decided by the first line of this table that fits (`after_dump` in `hang.rs`):

| What is known when the dump is over | What follows |
| --- | --- |
| The process has ended, or said `session.done` | Nothing: its end comes |
| A crash request of the process was accepted meanwhile | The guardian ends it, in every role, once the server writes no dump of it any more |
| It has beaten since it was found to hang | Nothing: the watch reports its return |
| The dump still waited for its file at its limit, or it never began because it waited for its turn, or a process that asked for its own dump stopped it, and the process may have another dump (it had fewer than `PANIC_DUMPS_MAX`) | The process gets another whole limit, and with the next hang another dump. A disk that has to start up is no hang |
| Its plan entry says `restart: onFailure` | The guardian ends it with `hangTerminatedExit`; its end has the class `hang`, and it is started again ([guardian.md](guardian.md)) |
| Anything else | It stays reported until it beats |

The guardian ends a process in a look of its loop, and never while the server writes or may still write a dump of it: not
while a dump of its hang is being written, and not while a request of that process for a dump is open, from the
acceptance of its announcement on. A request that is open
for more than `OPEN_AT_MOST` (68 s, `REQUEST_WITHIN` and `DUMP_LIMIT`) was forgotten by a server that ended, and holds off
nothing. For `AFTER_ITS_DUMP` (2 s) after the server was done with a request the process is not ended either, because
it gets its answer only then and ends with its own code. A process that crashes while it is ended therefore has the dump
of its crash, or none if its request comes after the end; once its crash callback has asked, its class is `nativeCrash`
whatever its exit code. A process that has had all
its dumps and hangs again is ended without one under `onFailure`. A process that the server ends itself after `DUMP_LIMIT`
has the same code but no class `hang`, because the guardian did not end it for its hang.

An end that comes while the dump is being written waits for it, at most until the limit and the second after it. The
record of that dump then has the end. So does the record of a dump after which the guardian ends the process.

A user may send us such a dump, so it holds what shows where the process stands and little else: the stacks and registers
of its threads with their times and start addresses, its modules and those it unloaded, and its handles with their types
and the names of named objects, such as keys of the registry (`\REGISTRY\MACHINE` and `\REGISTRY\USER`) and events.
Measured with test programs on Windows 11, in the dump of a snapshot and in that of the process itself: neither the
environment nor the command line of the process is in it, and no name of a file or pipe that it holds open. The data of
the process and its threads (`MiniDumpWithProcessThreadData`) is left out, because it holds the command line.

### Limits

The server must not hold up the guardian or a process, so everything in it has a limit:

| Limit | Value | What happens then |
| --- | --- | --- |
| `DUMP_LIMIT` | 8 s for one dump, from the moment the server asks for its file, so the wait for its turn is part of it | Windows stops all threads of a process while it writes the dump, and nothing can call that off. So the guardian ends the process with `hangTerminatedExit` and logs `crash.dumpTimeout`. Windows calls the dump a success then, but parts of it are missing, so it is deleted, and the request fails with `CRASH_DUMP_FAILED` and the Windows error 1460. If several processes wait, one that has crashed is ended before one that panicked, and the next one only if the dump still goes on after 8 s more: the wait for the turn shortens only the first of these limits. The limit lies between `DUMP_WAIT_MS`, after which the client no longer waits, and `heartbeatTimeoutMs` |
| `TURN_LIMIT` | 3 s for the dump of a process that hangs to give way | The request fails, see [above](#the-dump-of-a-process-that-hangs) |
| `DUMP_WAIT_MS` and one second | For the dump of a process that hangs | It is stopped, and then left to itself. While its thread has the turn, every other dump fails at once |
| `STOP_LIMIT` | 2 s for the end of the server | The guardian ends without the thread. The thread holds the job only for the moments of a check, and it can no longer write into the log |
| `RESTART_DELAY_MIN`, `RESTART_DELAY_MAX` | 0, then 50 ms to 2 s | The pause before a new server. The first one comes at once, because the clients wait only 250 ms. After 60 s without an end it begins at 0 again |
| `START_WAIT` | 10 s for a start of a process to wait for a dump to be over (below) | The process is started all the same, and `proc.startWaited` says so as a warning |

The server ends by itself when a message has the wrong length, or by an error of the socket. All its connections break
then, and the clients connect again. A client that is connected and silent is normal, so it is never closed.

If the guardian itself is ended while it writes a dump, Windows closes its job, which ends the stopped process and all the
others. The `.part` and the socket stay behind. The next start removes the socket and looks into the
[`.part`](#what-stays-in-the-crash-folder).

While Windows writes a dump, it sets the error mode of the guardian to 0x8001 and 0x1 for some milliseconds, and then back
(measured on Windows 11 with a test program: about 5 ms of a dump of 65 ms, in every dump, and the same whether the
function comes from `dbghelp.dll` or `dbgcore.dll`). Both lack the flag that forbids error reports. A fast-fail of the
guardian in such a moment therefore leaves an event of Windows and what else the machine keeps of a crash. This was seen
once, with a dump half written. This stays open: nothing keeps the guardian itself from such a fast-fail in those
milliseconds.

A process that the guardian started in such a moment would inherit the mode. Ours set their own one first of all, but a
worker or a program that is not ours would not, and the guardian starts processes at any time, also to start one again.
So every start waits until no dump is written and the server does not wait for its turn: it takes the turn of DbgHelp
(`crash/turns.rs`) without waiting, and holds it while the process is set up (its environment, the files of its output,
its pipes) and created, until it is created and still suspended. The check of the folder of the web engine before a shell
starts comes before the turn. A dump that comes meanwhile waits that long, within its own limit; if that is more than
`TURN_LIMIT`, its detail says that a dump of a hang or a start held the turn. A start that
finds the turn taken lets the loop go on and looks again every 20 ms, up to `START_WAIT`, counted from when this start
became due; if another instance becomes due first, its own wait begins. `proc.startWaited` (info) then
has `role`, `instance`, `waitedMs` and `dumpOver` true. If the limit comes first, or a dump that was left to its thread
holds the turn and may never give it back, the process is started at once all the same: the line is a warning with
`dumpOver` false and `reason` `limit` or `leftBehind`. `START_WAIT` is longer than one dump of the server or of a hang,
not than a series of them, such as a dump of a hang that is followed by the request of a crash, or two crashes at once.
That is enough: the pass over the error modes of the job gives such a process the flag within half a second
([below](#the-error-mode-of-the-whole-job)). Only a process that is created in the few milliseconds in which a dump has
changed the mode of the guardian lacks it meanwhile, and only its crash in that half second could reach Windows Error
Reporting.

The server believes the processes of the same user as far as Windows does. Such a process can make minidumper reserve up
to 4 GiB with the length in one message, end the server again and again, or ask for a dump of the guardian itself. That
one stops all other threads of the guardian, also the one that watches over `DUMP_LIMIT`, and is deleted afterwards.

### Events

| Event | Level | Fields |
| --- | --- | --- |
| `crash.channelReady` | info | `path`, `bytes`, `limit` |
| `crash.channelFailed` | error | `error` |
| `crash.channelStopped` | warn | `detail`, `repeats` |
| `crash.channelRestarted` | info | `attempts` |
| `crash.liveSocket` | warn | `file` |
| `crash.socketStays` | warn | `path`, `detail` |
| `crash.dumpRequested` | info | `role`, `instance`, `pid`, `thread`, `exceptionCode`, `trigger`, and `message` for a panic |
| `crash.dumpWritten` | info | The same without `message`, and `processStartTime`, `file`, `dumpBytes`, `ms`. For the dump of a process that hangs: `role`, `instance`, `pid`, `processStartTime`, `trigger`, `file`, `dumpBytes`, `ms`, `dumpKind`, `dumpReason`, `privateBytes` and `commitHeadroom` as far as known, and `snapshotFailed` if Windows gave no snapshot |
| `crash.dumpFailed` | error | `error`, and the fields of the request if it is clear whose it was, else `waiting` with `role`, `instance` and `pid` of each process that waited. For the dump of a process that hangs: `error`, `role`, `instance`, `pid`, `processStartTime`, `trigger`, the four fields of its kind if it had its turn, and `snapshotFailed` if Windows gave no snapshot |
| `crash.dumpTimeout` | warn | `role`, `instance`, `pid`, `limitMs`: the guardian ended this process |
| `crash.recordFailed` | error | `role`, `instance`, `pid`, `error` |
| `crash.previousDump` | warn | `file`, `instance`, `pid`, `dumpBytes`, and `exceptionCode` if the dump has one |
| `crash.folderTrimmed` | info, or warn if `failed` is not 0 | `files` and `bytes`: what was removed. `failed`: the files that could be neither removed nor finished |
| `crash.folderIsLink` | warn | `path` |
| `crash.requestRefused` | warn | `pid`, `reason`, `repeats`, and `detail` if a call of the check failed |
| `crash.library` | warn | `library`, `text`, `repeats`: a warning or an error of minidumper or of a crate below it. A refused request gives one as well, "failed to capture minidump: no announcement was accepted" |

An event with `repeats` is logged when it happens and then at most once a minute, for each reason or each statement of a
crate. `repeats` counts what happened since its last line; what is counted after the last line of a run is not reported.
The other fields are those of the occurrence that is logged, so a second process that is refused for the same reason within
a minute is only counted.

## The error mode of the whole job

A process inherits the error mode that keeps Windows Error Reporting away, but it can set another one, and the web engines
do. So the guardian looks at every process in its job each time it looks after its children, twice a second, and adds
`SEM_NOGPFAULTERRORBOX` where it is missing (ADR-0027 item 6; `Job::repair_error_modes` and
`crates/utai-guardian/src/error_mode.rs`). The list of the job has the processes that the children started as well, at any
depth. A pass over 80 processes took 0.2 ms in the median (measured in a debug build).

Windows documents no call for the mode of another process. `NtQueryInformationProcess` and `NtSetInformationProcess` have
it as `ProcessDefaultHardErrorMode`, and there the lowest bit, `SEM_FAILCRITICALERRORS`, is the other way round: 0x8003 reads
as 0x8002. So the guardian never writes a constant, but the value that it has read with the missing flag. What the process
changes between the two calls is lost.

A crash is safe only from the next look on. Until then, for about half a second after its start or after a change, and longer
while the loop starts a child or finishes an end, a process can be without the flag, and a fast-fail leaves a record of
Windows.

While the [dump of a process that hangs](#the-dump-of-a-process-that-hangs) is being written, its clone is in the list as
well. In a test the clone had the mode of its process; when that lacked the flag, a pass gave it to both, and no pass
failed. Still, until the loop has the result of the dump, at most until its limit and the second after it, a pass neither
logs nor remembers what failed with a member, because that member can be the clone. A failure with a real process comes
again in the next pass after that. A dump that was left to its thread can keep its clone longer, and a failure with it is
then logged once. A list of the job that cannot be read is logged as always.

| Event | Level | Fields |
| --- | --- | --- |
| `proc.errorModeRepaired` | info | `imageName`, `pid`: the first process of this image that got the flag back. Later ones are not logged. `imageName` is null if the name could not be read; all such processes share one line |
| `proc.errorModeFailed` | warn | `pid`, `error`: the first process with which this call failed with this error. `pid` is null if the list of the job could not be read |

## The test child

`test-child` ends itself in every way of the table above, and by a panic, so that tests see what the client and the
guardian make of it. [guardian.md](guardian.md) lists its modes. It starts the client in each of them. With `--no-client`
a trigger only sets the same error mode, so it leaves no report of Windows either; a trigger refuses to run in any other
mode. Before it crashes it writes `trigger <thread id> <trigger>` to stdout, so a test can tell a crash from a process
that never came so far. The crash matrix of the drill kit runs all of them under the real guardian and judges what is left
([drill-kit.md](drill-kit.md)).

Three choices need a reason:

- No trigger needs a C++ compiler. `cppException` raises the exception of Windows that carries every C++ exception, but
  without the object and the type. `cppException --thread` throws one that has them: on Windows the standard library
  unwinds a panic with a C++ exception of its own type. The other C runtime failures call the functions that compiled C++
  calls.
- `stackOverflow --thread` uses a thread that the standard library did not make, because native code starts such threads
  and they have their reserve from the client.
- `heapCorruption` in a test runs a fresh copy of the program, for the reason above.

`requestDump` crashes nothing. It asks the server for a dump of the living process, by default as a panic does. Its
options change what the announcement claims, or leave the announcement out, so that a test sees what the server refuses.

The contract mode `missingDll` is a program of its own, `test-missing-dll`: Windows ends it with 0xC0000135 before any
code of it runs. The declaration in `src/missing_dll.rs` alone makes the import (`raw-dylib`), so a build needs neither
the DLL nor an import library. Whoever starts it needs the error mode of our programs, because the child inherits it: the
guardian has it, and a test that starts the program itself sets it first. Without the mode Windows can show a dialog.
