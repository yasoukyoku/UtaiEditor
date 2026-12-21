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
