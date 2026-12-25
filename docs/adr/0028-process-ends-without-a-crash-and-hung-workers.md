# ADR-0028: Process ends without a crash, and hung workers

- Status: Accepted; item 3 superseded by ADR-0039
- Date: 2026-12-22

## Context

ADR-0013 item 12 sorts process ends into five classes. Two kinds of end fit none of them: a process that reports a structured error and then ends, and a nonzero exit code that is no crash, such as the 1 of "End task" in Task Manager. Calling them crashes would be wrong, and a silent exit is defined by the code 0.

ADR-0013 item 9 lets the guardian restart a hung worker. A worker runs because core asked for it with a task. After a restart by the guardian, the new process would have no task.

## Decision

1. Supersedes ADR-0013 item 12. Every process end whose exit code the guardian knows falls into one of six classes; an end without an exit code (the guardian could not read it, or gave the process up) has none. This ADR owns the classes; other ADRs refer to them. Each class has an explanation in ja, en and zh and an attached log bundle. The first class that fits applies.
   - Hang: the heartbeat stopped, and the guardian ended the process after a dump of it, or after it had used up its dumps; whether the dump was written or not. A process that is stuck in its own crash is a native crash.
   - Python error: the traceback came over the protocol.
   - Native crash: the process ended with a code after its crash handler had asked for a dump, or the exit code is a crash code: an error code of Windows itself (0xC0000000 to 0xC000FFFF), a wrong alignment, a breakpoint or a single step (0x80000002 to 0x80000004), the exception code of C++, of its loader for late DLLs, of .NET or of Chromium without memory, the code with which Crashpad ends a process whose crash it could not write (0xFFFF7001 to 0xFFFF7003), or the code of a Rust panic that ended the process (101); with the faulthandler file or the dump. The codes for Ctrl+C, for a debugger that ended and for a process that was ended while it started are not crashes.
   - Clean exit: exit code 0 and a "done" message.
   - Silent exit: exit code 0 without a "done" message. It is a failure.
   - Error exit: any other exit code. If the process sent a structured error, that error is shown with it.
2. Supersedes ADR-0013 item 9. Workers report liveness by heartbeat. When a heartbeat deadline passes, the guardian writes a dump of the worker from outside, ends it and reports. It does not start a worker again that core asked for: the end is reported to core, and core asks for a new worker when a task needs one, within a budget. ADR-0013 owns the heartbeat interval and timeout values and the budget (open).
3. Supersedes ADR-0013 item 26. The guardian receives the heartbeats of core, the audio process and the shell's main process. Each beat comes from the thread that does the work of the process: the dispatch loop of core, the dispatcher of the audio process, the event loop of the shell. A process announces a long step with a busy note in a heartbeat, which counts for at most 30 s. The guardian counts only time in which its own loop ran on schedule, so sleep, a changed clock and a stopped guardian cause no verdict. A process under a native debugger, or suspended by somebody else than a dump that the guardian writes of it, is not judged, and after such a stop it has half its limit to beat again. A dump of the guardian's own that holds the process does not keep it from being judged or ended. A silent process that still uses processor time, but less than the limit, gets up to three times the limit. Third-party programs send no heartbeat and are not judged by one. (superseded by ADR-0039)

## Consequences

- A user who ends a process in Task Manager, or whose resampler rejects a file, is not told that a program crashed.
- The guardian decides every class except Python error from the exit code, the "done" message, the request of the crash handler and its own verdict. A Python error is known to core, which has the traceback from its own link to the worker.
- A program that ends with a crash code on purpose is shown as crashed. A program whose `abort()` ends it with the code 3 (a debug C runtime, the older msvcrt, or a program that turned off the fault report) is shown as an error exit; the release C runtime ends it with a fast-fail, which is a native crash.
- Core needs a budget for workers that end again and again before the first of them ships.

## Alternatives considered

- Counting every other nonzero code as a crash, as Chromium does on Windows after it has set aside 1, Ctrl+C, the debugger codes and out-of-memory. Not chosen: our programs and third-party tools use small codes for errors that they handle.
- Counting these ends as silent exits. Not chosen: a code is information, and the class would hide it.
- A restart of the worker by the guardian with the old request. Not chosen: the guardian would have to know tasks, which core owns.
