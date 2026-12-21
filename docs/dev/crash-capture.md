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
ours. Nobody replaces a file: a writer that finds its name taken moves on by one millisecond.

### The dump reader

`read_dump` tells the guardian whose dump the server wrote, and the tests whether a dump is whole. It checks each place
that the file names before it reads it. It refuses a file that is cut anywhere inside its header, its streams, the stacks
and registers of its threads or the memory it lists, one of more than 4 GiB, and one whose numbers cannot be true. A dump
without an exception, a pid or a thread list is not refused; those facts are then absent.

## The client in each process

`crates/utai-crash` is the part inside a process. Its `start` is the first call in `main` and does this, in this order:

1. It sets the error mode to 0x8003 (`SEM_FAILCRITICALERRORS`, `SEM_NOGPFAULTERRORBOX`, `SEM_NOOPENFILEERRORBOX`), as a
   whole value and not in addition to what the parent handed down.
2. It attaches the callback with crash-handler.
3. It connects to the guardian's dump server, whose path is in `UTAI_CRASH_SOCKET`. A process without that variable has no
   server.

`start` never fails. It returns a `StartReport`, whose `fields` are those of the event `crash.capture` in every process:
`inheritedErrorMode`, `errorMode`, `handler`, `channel` and `leavesDumps`. The event is a warning when `complete` is
false, that is, when something that was asked for is missing. `leavesDumps` says in one word whether a crash that reaches
the callback would leave a dump.

So far the guardian and test-child call `start` and `report_panics` ([below](#the-test-child)). The guardian gives no
socket, because it writes the dumps of the others and has nobody to write its own: its `leavesDumps` is false, and
`guardian.panic` always says `noChannel`. The audio process already marks its recoverable regions
([audio.md](audio.md)).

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
holds: such a process does not end by itself and leaves no dump. Ending it is left to the limit for a process that hangs,
which the guardian does not watch yet.

The callback allocates nothing, takes no lock of ours, formats nothing and logs nothing. The head of `src/handler.rs`
lists the functions of Windows that it calls, and which of them use the heap of the process. A test measures the stack
that it needs, with everything below our own frames: at most 6 KB in a debug build and 4 KB in a release build. The main
thread and the threads of the standard library keep about 20 KB back for a stack overflow. A thread that native code
starts keeps nothing back. The callback works there too as a rule, but when no server listens and it has to connect, a
debug build now and then overflows a second time. The process then ends with 0xC0000005.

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

## The test child

`test-child` ends itself in every way of the table above, and by a panic, so that tests see what the client and the
guardian make of it. [guardian.md](guardian.md) lists its modes. It starts the client in each of them. With `--no-client`
a trigger only sets the same error mode, so it leaves no report of Windows either; a trigger refuses to run in any other
mode. Before it crashes it writes `trigger <thread id> <trigger>` to stdout, so a test can tell a crash from a process
that never came so far.

Three choices need a reason:

- No trigger needs a C++ compiler. `cppException` raises the exception of Windows that carries every C++ exception, but
  without the object and the type. `cppException --thread` throws one that has them: on Windows the standard library
  unwinds a panic with a C++ exception of its own type. The other C runtime failures call the functions that compiled C++
  calls.
- `stackOverflow --thread` uses a thread that the standard library did not make, because native code starts such threads
  and they keep no stack back. With a server that listens the callback worked on it every time (measured: 260 of 260 in
  a debug build and as many in a release build).
- `heapCorruption` in a test runs a fresh copy of the program, for the reason above.

`requestDump` crashes nothing. It asks the server for a dump of the living process, by default as a panic does. Its
options change what the announcement claims, or leave the announcement out, so that a test sees what the server refuses.

The contract mode `missingDll` is a program of its own, `test-missing-dll`: Windows ends it with 0xC0000135 before any
code of it runs. The declaration in `src/missing_dll.rs` alone makes the import (`raw-dylib`), so a build needs neither
the DLL nor an import library. Whoever starts it needs the error mode of our programs, because the child inherits it: the
guardian has it, and a test that starts the program itself sets it first. Without the mode Windows can show a dialog.
