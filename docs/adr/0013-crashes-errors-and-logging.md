# ADR-0013: Crashes, errors and logging

- Status: Accepted; items 5 and 7 superseded by ADR-0027; items 9, 12 and 26 superseded by ADR-0028; item 28 superseded by ADR-0029; item 25 superseded by ADR-0033
- Date: 2026-12-06

## Context

The rule for this area is simple: nothing may disappear silently. Both earlier projects broke it, in opposite ways.

- UTAI (v1) ran one Python sidecar that also hosted native code (torch/CUDA, a library that loaded third-party VST DLLs, pyworld, faiss). It had no faulthandler and no log file; backend output went to the console. When the sidecar exited, the shell showed the last stderr chunks and quit the whole app. Nothing restarted it. Health was checked only at startup, so later hangs went unnoticed.
- UtaiSynthesizer (v2) ran everything in one process built with `panic = "abort"`. A NaN that reached `unwrap()` in a sort comparator killed the app. Finding it took four fix rounds and two wrong hypotheses (memory, driver), because a panic hook arrived only in round three. v2 later added a panic hook, a sentinel file per process and a next-start read of the Windows event log. Deaths became traceable, but the app still died as a whole.
- v2's next-start read of the event log took only Application Error events that named its own executables. A crash of a renderer alone therefore stayed invisible to the user.
- v2's capture code swallowed its own failures: the result of creating the log folder was discarded, the file writer reported success when no file could be opened, and the lossy log channel dropped its backlog on abrupt death. It had no dumps, no hang detection and no WebView process-failure handler.
- Moving audio into native code moves the fault surface; it does not remove it. In v2 a SoundFont parser asserted on non-RIFF input and a sampler panicked on bad files, and under `panic = "abort"` the whole app vanished.
- A v2 training run hung after a data-loader thread died on Windows error 1455. The protocol never reached "error" or "done", so the job kept showing "running".
- The larger pain was silent degradation: pipelines reported success with bad output (training on CPU, 369 of 370 slices failed and accepted, a base checkpoint that never loaded). v2's settings page also swallowed the failures of its hardware queries (GPU, inference device, CUDA, data folder).
- Error text leaked: v2 flattened errors to strings and the frontend matched codes by substring. Raw third-party C++ errors with build-machine paths reached users. Codes raised in Python had no translations and no check. A translated label was stored as a data identifier. A converter showed its raw non-English stderr to users.
- Logs must state facts. A v2 log line that listed a fallback chain was read as a failure report.

Windows facts that shape the design (as of 2026-12):

- Fast-fail (0xC0000409) cannot be caught in-process; no exception handler runs. It covers Rust `abort`, every panic under `panic = "abort"` once the hook returns, Rust's default allocation-failure path, and CRT `abort`/`terminate`.
- An unhandled C++ exception normally ends there too (CRT filter, then `terminate`, then `abort`), so the supervisor sees 0xC0000409, not 0xE06D7363. Python's faulthandler ignores C++ exceptions and cannot see fast-fail.
- The only portable way to get a dump of a fast-fail death is a WER runtime exception module. It needs one value under `HKCU\Software\Microsoft\Windows\Windows Error Reporting\RuntimeExceptionHelperModules` (no administrator rights) and Windows 10 build 19041 or later. The supported minimum, Windows 10 22H2, meets this. The value name is the module's absolute path. WER LocalDumps needs HKLM and administrator rights.
- Heap corruption (0xC0000374) skips the unhandled-exception filter; only a vectored handler inside the process sees it. It often still leaves an Application Error event (from field reports; not reproduced).
- A stack-overflow handler runs only on the guaranteed stack reserve: 20 KiB on Rust std threads, none by default on threads that native libraries create.
- Windows has no OOM killer (inferred; no Microsoft source describes one). When commit runs out, allocations fail, and each runtime turns that into its own death (in Rust, a fast-fail).
- Hangs, external kills and power loss run no code in the dying process. Only a supervisor, or the next start, can report them. A hung process can be dumped from outside (`MiniDumpWriteDump` or `PssCaptureSnapshot`).
- After CUDA errors 700, 719 and 702 the process must be terminated and relaunched. After DXGI `DEVICE_REMOVED` the device must be recreated.
- Job completion-port messages are not guaranteed, and their "abnormal exit" list omits 0xC0000409 and 0xC0000374. The supervisor must hold a process handle and read the exit code itself.
- Rust reports exit codes as signed integers (0xC0000409 shows as -1073740791). v2 logged them as plain decimals.
- WebView2 reports `ProcessFailed` with a kind. The app must recreate the view after a browser-process exit and reload after a renderer exit; GPU and utility exits recover by themselves. Tauri exposes the controller but registers no handler. Electron, the other shell candidate (ADR-0015), has built-in process-gone events and Crashpad with a configurable dump folder.
- WebView2 reports whether a document is playing audio, and it reports this even while the view is muted.
- Children inherit the error mode. A system error dialog in a child that nobody can see blocks that child (v2 hit this).

## Decision

Crash capture

1. Every Rust process installs the `crash-handler` crate (unhandled-exception filter, heap-corruption vectored handler, abort, purecall), whose callback asks the guardian's `minidumper` server for a dump. The panic hook writes a structured record to the process log and asks the guardian to write a dump (item 24 narrows the dump request in the audio process).
2. The guardian (ADR-0002) hosts the `minidumper` server. Dumps go to `logs/crash/` under the app root (ADR-0014), with a size cap and a retention period.
3. Every Python worker enables faulthandler in the first lines of its bootstrap, writing to stderr, whose text stands in the worker's text log (item 17b), and installs `sys.excepthook`, `threading.excepthook` and `sys.unraisablehook`. Launch flags are fixed in ADR-0011.
4. The UI handles WebView process failures. Depending on which process died, it reloads or recreates the view and pulls state again from core (ADR-0015).
   - 4a. Renderer deaths are classified from the shell's own events: WebView2 `ProcessFailed`, registered through Tauri's `with_webview`, or Electron `render-process-gone` with its reason. The guardian logs each one with that kind. A next-start read of the event log alone is not enough (see Context).
   - 4b. The shell's audio-state guard (ADR-0015 item 12) reports `UI_AUDIO_EMITTED`; this ADR owns the code and its logging. The state is reported even while the view is muted, on WebView2 and on Electron 45.6.1 (measured with a tone in a muted window, `tools/dev/electron_windows.py`).
5. The guardian calls `SetErrorMode` at start, before it spawns anything, so that critical-error and file-open dialogs cannot block a child (children inherit the mode). Whether the WER fault UI can still block a child, and how it is hidden while reporting stays on, is part of the open flag set (see Open questions). This ADR owns the error-mode and job flags, and one rule is fixed: no process that registers the WER runtime exception module (item 7), and no job that contains one, sets `SEM_NOGPFAULTERRORBOX` or `JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION`. It is documented that `SEM_NOGPFAULTERRORBOX` stops Windows Error Reporting, so the Application Error event is lost, and the job flag forces that mode on every process in the job. That the flags also stop the module is inferred. Windows Error Reporting therefore stays active: it keeps the Application Error event, and it lets item 7 capture a dump in every process that registers the module. The guardian's top-level job (ADR-0002) contains such processes, so it sets neither flag. The rest of the flag set, and the flags of jobs that hold only third-party executables, are open (see Open questions). (superseded by ADR-0027)
6. Protocol and heartbeat travel on named pipes (ADR-0003 item 4), never on stdout. Dedicated threads drain each child's stdout and stderr continuously into rolling log files, so a full pipe can never block a child.
7. Fast-fail dumps come from our WER runtime exception module (a DLL). The owner decided this on 2026-12-06: the HKCU value may exist while the app runs and is removed on clean exit. Writing the registry value and registering the module are separate steps:
   - a. At start, before it spawns anything, the guardian writes the HKCU `RuntimeExceptionHelperModules` value. Its name is the absolute path of our module DLL.
   - b. Registration is per process. Every process whose fast-fail death should produce a dump calls `WerRegisterRuntimeExceptionModule` at start and `WerUnregisterRuntimeExceptionModule` before it exits. These processes are the guardian, core, audio and the Rust workers. Whether Python workers and the shell's main process also register is open.
   - c. On clean exit the guardian deletes the value, after every registered child has exited.

   It is the only registry value the portable build writes (ADR-0014). (superseded by ADR-0027)
8. The guardian decodes every exit code as NTSTATUS (hex and name) in logs and reports.

Hangs and GPU resets

9. Workers report liveness by heartbeat. When a heartbeat deadline passes, the guardian writes a dump of the worker from outside, terminates it, reports, and restarts it. This ADR owns the heartbeat interval and timeout values (open). (superseded by ADR-0028)
10. CUDA errors 700, 719 and 702 and DXGI `DEVICE_REMOVED` are classified as "GPU reset, restart the worker". Restarts count against a crash budget, and a fallback strategy applies when the budget is spent. This ADR owns the crash budget and the fallback rule; the lanes a GPU fallback can move to are defined in ADR-0010. A fallback is never silent; the user is told what happened.

Tasks and process ends

11. Every task reaches a terminal state: completed, failed, cancelled or lost (ADR-0003). A worker crash makes its task failed, with a diagnosis: which process died, the decoded exit code, the last log lines and where the dump is. The UI shows it, and the user can copy it and open its folder.
12. Every process end falls into one of five classes. This ADR owns the classes; other ADRs refer to them. Each class has an explanation in ja, en and zh and an attached log bundle.
    - Clean exit: exit code 0 and a "done" message.
    - Python error: the traceback came over the protocol.
    - Native crash: the decoded exit code, with the text of faulthandler in the worker's text log or the dump.
    - Hang: the heartbeat stopped; dump, then terminate.
    - Silent exit: exit code 0 without a "done" message. It is a failure. (superseded by ADR-0028)
13. When the shell's main process dies (the whole ui, ADR-0002), the guardian acts as ADR-0002 item 3 defines; renderer deaths alone are handled by item 4.

Errors

14. One error-code table serves Rust, TypeScript, Python, components and scripts. This ADR owns the table; its texts live in the message catalogue (ADR-0016). A build-time check fails when a code lacks ja, en or zh text or an action hint.
14a. The report window has its texts in the shared catalogue. A script of the repository writes them and the error messages that it can show as data into the launcher, and the CI checks that this copy is current. Its language is the setting of the interface, else that of Windows, else English. (settled on 2026-12-23)
15. Between processes an error travels as `{code, params, englishDetail}`, the wire format owned by ADR-0003. Raw third-party error text goes to the log only, never straight to the user. Data identifiers never use translated strings.
16. "Cannot read" (permissions, locks, antivirus) and "file is corrupt" are separate codes. "Cannot read" carries the OS error code; "file is corrupt" carries the parse or validation detail (ADR-0014).

Logs and diagnostics

17. Every process writes its own rolling log from its first line. The Electron shell writes its lines to stdout and the guardian writes them into its log file, because rule 6 of `docs/dev/ui-audio-lint.md` keeps file access out of the shell's TS (`docs/dev/shell-electron.md`). Logs are English only. Timestamps use local time with the UTC offset. Lines state facts, not intentions.
17a. A line of a log is one JSON object with `t` (local time with the UTC offset and milliseconds), `lvl` (`error`, `warn`, `info` or `debug`), `role`, `pid`, `tid`, `run`, `evt` (an event name of two ASCII parts, `area.pastEvent`), `msg` (an English message) and `f` (an object of fields), then `code` and `lost` when there is something to say. A line has at most the contract's `logLineMaxBytes` without its line end; a longer one is cut in `f`, and a line that could not be written is counted in `lost` of the next one. A log writes a chain of files `<instance>.<run8>.<n>.jsonl` in `logs/`, where `run8` is the first 8 digits of the run id and `n` counts from 0. It goes on in the next file before a line would cross the contract's `logRotationBytes`, and a chain keeps its first file and its last three. `docs/dev/logs.md` lists the keys, the levels, the shared events and the limits; each program's page lists its own events. (settled on 2026-12-22)
17b. What the guardian reads from a child's stdout and stderr (item 6) goes into a text file of its own beside the child's events, `<instance>.<run8>.stdio.<n>.log`, never into the child's JSON log; only a child that hands over its own log on stdout, as the Electron shell does (item 17), has its lines of events written into its JSON log by the guardian. So each file has one writer, and a flood of text pushes only text out of its chain. Each line begins with the time at which the guardian read it, in the form of `t`, unless the clock cannot be read, then `out` or `err` and the text. faulthandler writes to stderr, so its text stands in this file (item 3, ADR-0011 items 10 and 16). (settled on 2026-12-22)
17c. The text that our programs write themselves, messages, event names and codes, is English. Data values, such as the names of devices, paths, file names and the captured lines of item 17b, are written in UTF-8; non-ASCII characters are not escaped. The guardian changes a captured line only where it is too long, which it cuts, where it holds a carriage return, which it writes as `\r`, and where its bytes are no UTF-8, which become U+FFFD with a mark; `docs/dev/logs.md` gives the bounds. A message of Windows, which is in the language of the user, is neither: a log or crash record carries the number and kind of the error instead of its text. The Electron shell changes some values before it writes them, such as pipe paths, run ids and long texts; `docs/dev/logs.md` lists these changes. (settled on 2026-12-22)
17d. The guardian deletes the logs of old runs once at each start, before it starts any child, a whole run at a time. The time of a run is the last write of its newest file, which after a power loss can be as old as the last flush of that file. A run that is still going stays, and so do the newest run that has ended and the newest that has ended at or before now, which differ only when the time of a run lies in the future; none of them counts. A run whose files cannot be looked at stays and does not count either. Any other run stays while its newest file is at most 30 days old and the runs that count fit into 256 MiB together; a run that does not fit is deleted, and the walk goes on with the next older run. A time in the future counts as no age, and the runs with such a time come last in the walk, the nearest first. Only regular files in `logs/` itself whose whole name is that of a log (items 17a and 17b) are deleted, never recursively, and of the reparse points only links and junctions count as no file; `logs/crash` keeps its own cap and retention (item 2). A `logs` folder that is itself a link or a junction is not swept at all, and the guardian logs that at warn. (settled on 2026-12-22)
18. The in-app log panel reads these files from disk, not from UI memory, so the logs survive a UI crash. The panel can export, copy and open the log folder. A log that cannot be opened or written is itself reported in the UI.
18a. Core reads the log files for the panel, on a thread of its own and never on its dispatcher, and answers the contract's `log.sources` and `log.read` (ADR-0003). No shell reads a log file, so rule 6 of `docs/dev/ui-audio-lint.md` stays as it is. Core reads them with the outcomes and the retries of every read of a file (ADR-0014 items 10 and 16). A page names a file, never a path, and gets whole lines, or the start of a line that is too long, forwards or backwards; it follows a file by asking again while it is visible. While core is down, the panel reads nothing. (settled on 2026-12-22)
19. There is a diagnostic mode. Temporary probes sit behind a switch.
20. One click exports a diagnostic bundle (logs, crash records, process-end classifications) as a local file. By default the bundle redacts the user's own file-system paths.

Visible degradation

21. Pipeline stages return their results with structured diagnostics (defined in ADR-0005), and every degradation among them is shown to the user.
22. Rendered segments that are silent or nearly silent are reported as a degradation.
23. Audio glitches and silences are degradations with error codes. They cover underrun counts and device-stall events; stream rebuilds and disconnect reasons (the six reasons and the HRESULT classes of ADR-0020); session mute, volume 0, ducking and a per-application device redirect; a Bluetooth hands-free switch where it can be detected (ADR-0020); and holds (ADR-0008). Each is reported with its project position. A device or audio-stack probe that fails is shown as "unknown" with its HRESULT, never as an empty or default state (ADR-0019). The device thread never logs; counters and a reporter thread carry the data (ADR-0008).

Audio process faults

24. The audio process is built with `panic = "unwind"`. Decoding, file parsing and graph building run under `catch_unwind` and end as coded errors for the voice or task that requested them (its owner token, ADR-0008). The device callback contains no panicking calls (no `unwrap` or `expect`). In the audio process the panic hook writes the structured record of item 1 for every panic, but it asks for a dump only for a panic outside a `catch_unwind` region; a caught panic is reported through its coded error.
25. If the audio process dies anyway, the guardian restarts it. While it restarts, the transport shows that audio is restarting, with its error code (the transport state machine is ADR-0008's). Held auditions are silent. The transport comes back paused at the last published position. A running export ends as failed with the diagnosis of item 11, and its partial file is removed or flagged. (superseded by ADR-0033)

25a. Core keeps a record of each export in the data root, from before the audio process is asked for it until the user can know its end. A core that starts reads the records of the core before it and tells the ends that nobody has heard of. An export among them that the audio process does not know ends as after the death of that process (ADR-0033). A partial file that core could not remove is looked at again when core starts, for a limited number of records and of days. Core removes only a path that it makes itself, never one because a record names it. (settled on 2026-12-24)

25b. Core tells the windows. When its link to the audio process ends, it shows the transport paused at the last position that the audio process told it, and says that audio is restarting; it does not wait for the guardian. When a new audio process runs, core sets that position, paused, and says that audio runs. After a Stop from the report window the transport comes back stopped. The shells and the guardian send no notice of their own. (settled on 2026-12-24)

25c. While it plays, the audio process tells core its position about every 100 ms. This is the published position of item 25: the last frame handed to the output. After a restart the transport stands there, so it is within about 0.1 s of the place where the sound ended, usually before it. What the device still held is not made up for. A new audio process has a new epoch. (settled on 2026-12-24)

25d. A project whose loading ended the audio process twice in a row is not loaded again by itself. The user is told and can ask for it. (settled on 2026-12-24)

25e. The user can start an audio process that stays off once more. This clears neither count, and is refused if the end of the old process is not known. (settled on 2026-12-25)

Liveness of core, the audio process and the shell

26. The guardian receives the heartbeats of core, the audio process and the shell's main process. Each beat comes from the thread that does the work of the process: the dispatch loop of core, the dispatcher of the audio process, the event loop of the shell. A process announces a long step with a busy note in a heartbeat, which counts for at most 30 s. The guardian counts only time in which its own loop ran on schedule, so sleep, a changed clock and a stopped guardian cause no verdict. A process under a native debugger or suspended is not judged. A silent process that still uses processor time, but less than the limit, gets up to three times the limit. Third-party programs send no heartbeat and are not judged by one. (settled on 2026-12-22) (superseded by ADR-0028)
27. A hang of core, the audio process or the shell's main process leads to a dump from outside. The process is ended and started again only where its launch plan entry allows a restart, and only if it is still silent after a dump of it, or after it has used up its dumps; whether the dump was written or not. A process whose crash request the guardian has accepted and that does not end is ended in every role, once the guardian finds it silent. (settled on 2026-12-22)

Starting again

28. An instance is started again after a failed start and after every end with an exit code except a clean exit, if its launch plan entry allows it: at most three times in any 300 s, after 0 s, 1 s and 5 s. Then it stays off, with an error code that the user sees. Only time resets the count. The number for the shell's main process is open. (settled on 2026-12-22) (superseded by ADR-0029)

## Consequences

- A crashed worker becomes a failed task with a diagnosis, not a vanished app. One report should be enough to diagnose most failures.
- The panics that killed v2 through a fast-fail now produce a dump, because the panic hook asks for it first (item 1). So does `abort` of the C runtime, through the crash callback. A fast-fail that reaches neither leaves none (ADR-0027).
- A renderer death is logged with its kind, even though no Application Error event names our executables (item 4a).
- Sound from a UI webview becomes a visible error, not unexplained audio (item 4b).
- A bad audio file costs one coded error, not the audio process (item 24). A panic that escapes `catch_unwind`, an abort or a fast-fail still ends the process; item 25 then applies.
- Silence that the engine can detect during playback carries a reason, a code and a project position (item 23).
- The crash drill of the prototype phase gets concrete pass criteria: kill each process and inject faults; the UI stays, the document is not lost, the user sees the reason. Fault-injection switches (ADR-0010) make each fallback path run for real.
- Error texts are complete in three languages by construction. The cost: no new error code merges without three texts and an action hint.
- The heap-corruption handler and the crash-handler callback run inside a damaged process. Their request for a dump may fail or deadlock (untested). On native threads without a stack reserve, stack-overflow capture may fail. Exit code and stderr still remain.
- On Windows, faulthandler is a first-chance handler. It may log as fatal an exception that a native library later handles (inferred). Reports must rely on the exit code, not on that text alone.
- A native call that holds the GIL can starve a Python heartbeat thread and cause false hang kills. Timeouts must be generous.
- Dumps of GPU and ML workers can be large and can contain user audio and paths. The size cap and retention period limit disk use. Privacy depends on the dump type and on whether dumps enter the bundle, both still open; path redaction applies to text files only.
- If the guardian itself dies, the kill-on-close job ends the whole tree by design (ADR-0002). Only the next start could report that, and only if the per-launch sentinel (see Open questions) is adopted; until then the app does not report a guardian death.
- Unverified: whether the WebView2 runtime and crash handlers work inside a kill-on-close job with no breakaway. The ADR-0002 prototype must test it. Security software may flag a process that opens sibling processes and writes dumps (also unverified).
- WER, `SetErrorMode`, NTSTATUS and job objects are Windows-only. `crash-handler` also supports macOS, but a Mac port needs its own equivalents for the rest (inferred, not researched in depth).

## Alternatives considered

- In-process capture only (the v2 approach: panic hook, sentinel files, a next-start event-log read). It dies with the process, misses dumps, hangs and WebView failures, and the event-log read is Windows-only.
- No WER module: accept exit code, stderr and the panic record for fast-fail deaths. Fully portable and registry-free, but no dump for the class that killed v2. Rejected on 2026-12-06 by the owner decision recorded in item 7; chosen since by ADR-0027.
- WER LocalDumps. Needs HKLM and administrator rights, which breaks portability.
- Crashpad or sentry-native. Strongest capture, with its own WER module. Crashpad needs a GN/depot_tools build; sentry-native wraps it with CMake but is still a C/C++ dependency, writes the HKCU value by itself whenever its WER DLL is present, and its default model is cloud upload.
- Breakpad. Superseded by Crashpad; captures no fast-fail.
- Supervisor only (exit codes and stderr, no dump library). Kept as the base layer, but alone it gives no stacks for in-process crashes.
- `SEM_NOGPFAULTERRORBOX` and `JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION` for our own processes and their jobs, as one research report suggested. Rejected by item 5: both turn off Windows Error Reporting and, by inference, the module of item 7. ADR-0027 has since chosen the first. A second report's proposal of the second for jobs that hold only third-party resamplers stays open there.
- `panic = "abort"` in the audio process. Rejected by item 24: one bad file would end all playback, as it ended the whole app in v2.
- Status messages on stdout (the v2 training sidecar used JSON lines there). Library prints mix into the channel, and a full pipe can block the child.
- Error codes defined per language and per process (v2). The lists drifted, codes were matched by substring, and some had no translation.
- The captured output of a child in its own JSON log. Two writers of one file overwrite each other's lines or break its rolling, and the file would no longer hold JSON alone. Rejected by item 17b.
- Non-ASCII characters of data values escaped as `\uXXXX`. A user could no longer read or search the names of their own devices and files in a log; only `Get-Content` of PowerShell 5.1 without `-Encoding UTF8` reads the escaped form better. Rejected by item 17c.
- A named module of the shell that reads the log files. It would need a second exception to rule 6 of `docs/dev/ui-audio-lint.md`, new routes in the contract and the same reading code in both shells; it could still read while core is down. Rejected by item 18a.

## Open questions

- Panic strategy for the guardian, core, the Rust workers and the shell's main process under Tauri: unwind (catch per task, keep serving) or abort (die and restart). For the guardian, abort means no restart: a guardian abort ends every child under kill-on-close (ADR-0002). The audio process uses unwind (item 24); how its panic hook knows whether a panic is inside a `catch_unwind` region is open. The v2 lesson is to use the same panic semantics in test and release builds.
- Dump type (minidump only, or full dumps on request), size cap and retention period.
- Heartbeat interval and timeout; Python `dump_traceback_later` as an in-process stack dump on hang.
- Restart policy values that ADR-0029 item 1 leaves open: the fallback order (for example GPU to CPU) and the budget of the shell's main process. Precedents: Chromium counts GPU-process crashes and falls back to another mode when a crash limit is hit, usually 3 crashes in a short time; VS Code stops restarting a remote extension host after 3 crashes in 5 minutes. After a crash, does a render retry by itself or stop and show the diagnosis first?
- A per-launch sentinel so that the next start can report guardian death and power loss (research recommends one). This also settles how a guardian death is reported (ADR-0002).
- Bundle redaction scope (paths only, or also user names inside file and project names), whether dumps go into the bundle by default, and whether any upload channel is ever wanted.
- The threshold for "nearly silent".
- Where the web engines' own crash dumps go, and whether the size cap and retention period of item 2 and the diagnostic bundle of item 20 cover them. The Electron shell's Crashpad writes into `Crashpad` in its user data folder, `webview/electron-45/` (`docs/dev/shell-electron.md`); research places WebView2's crash folder inside its user data folder (unverified), which lies under `webview/` (ADR-0014, ADR-0015).
- The form of the switches behind the diagnostic mode and temporary probes of item 19 and behind fault injection (ADR-0010 item 14), and whether release builds contain them. One candidate: a compile-time feature plus a runtime setting, both required before a process accepts diagnostic or fault-injection commands, with the feature left out of release builds.
