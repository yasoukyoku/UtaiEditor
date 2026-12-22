# ADR-0027: Our crashes do not go to Windows Error Reporting

- Status: Accepted
- Date: 2026-12-21

## Context

ADR-0013 item 5 keeps Windows Error Reporting (WER) active for our processes. It had two reasons: the Application Error event in the Windows event log, and item 7, a module of ours that WER loads after a crash and that writes the dump of a fast-fail. The price was not stated there: WER also makes a report of each crash, and the settings of the user's Windows decide whether that report goes to Microsoft. On 2026-12-21 the owner decided that a released application sends no records of its crashes to Microsoft.

This decision and the module were expected to go together: the module, or the crash callback of ADR-0013 item 1, would write our dump and end the process before WER makes its report. This was measured on 2026-12-21 on two offline test machines, Windows 11 (build 26300) and Windows 10 22H2 (build 19045), each crash twice. The kinds of crash were an access violation, a stack overflow, heap corruption, `abort` of the C runtime, a pure virtual call, an invalid parameter, `__fastfail` and `std::process::abort` of Rust; not every treatment ran with every kind. Both machines gave the same answers, except where the table says so. Every crash without a treatment left a report, the events 1000 (Application Error) and 1001 (Windows Error Reporting) and a record in the diagnostic data of Windows (`AppCrashEvent`), so a silent result means something.

| Treatment | What Windows records | Our dump |
| --- | --- | --- |
| The module writes the dump, whether or not it claims the crash for itself or ends the crashed process | Report, both events and the diagnostic record, for each of the six kinds tested | Yes |
| The module also ends WER's own process | No report, but event 1000 and the diagnostic record (tested with `__fastfail` and an access violation) | Yes |
| The program is on the user's list of excluded applications, with or without the module | No report, but event 1000 and the diagnostic record; on Windows 10 a report and event 1001 too for heap corruption | With the module |
| The crash callback ends the process after its dump | Nothing, for the kinds that reach the callback | Yes |
| The job limit `JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION` | Nothing for an access violation and a stack overflow; everything for the other four kinds tested | Not tested |
| The error mode `SEM_NOGPFAULTERRORBOX`; the crash callback writes its dump and leaves the end of the process to Windows | Nothing, for every kind | For the kinds that reach the callback |

So the diagnostic record is made before WER calls a module, and whoever wants the module accepts the record. `AppCrashEvent` belongs to the required diagnostic data of Windows: the name and version of the program, the exception code and the module that failed, without a dump (https://learn.microsoft.com/en-us/windows/privacy/required-diagnostic-events-fields-windows-11-24h2). The user's setting for error reports does not govern it. The test machines were offline, so the measurements show which records are made, not which are sent.

With the error mode, Windows still starts `WerFault.exe` for every kind but an access violation and a stack overflow. It ended within a tenth of a second and left neither a report nor an event nor a diagnostic record. A key with the id of the process, a time and a reason can stay in WER's own part of the registry. WER did not call the module in this mode (measured once, with `__fastfail` on Windows 11).

No treatment that was tested gives a dump of a fast-fail without a record of Windows. A fast-fail runs no code of ours in the process, unless the panic hook or the crash callback came before it:
- v2 died of panics under `panic = "abort"`. The panic hook asks for the dump before the process ends, whatever ends it (ADR-0013 item 1).
- `abort` of the C runtime and a pure virtual call reach the crash callback, although the process then ends with the code of a fast-fail.
- What is left: a failed security check in native code; `std::process::abort` and what the runtime of Rust ends with it, namely a failed allocation, a C++ exception that meets a Rust frame, and a panic inside the panic hook; and a library that ends the process on purpose, or that brings a C runtime of its own and calls its `abort` (inferred). For its own three cases Rust writes a line to stderr, and the guardian keeps it (ADR-0013 item 6).

The owner's decision of 2026-12-06 that allowed the registry value of the module (ADR-0013 item 7) therefore has no use any more. The open questions of ADR-0013 about the error-mode flags, the module, its registration and its registry value are answered or void.

## Decision

1. Supersedes ADR-0013 item 5. A crash of a process of ours leaves no report, no event and no diagnostic record of Windows Error Reporting. The error mode is `SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX` (0x8003). This ADR now owns the error mode and the job limits that concern crashes.
   - a. The guardian sets the mode at start, before it spawns anything. Windows hands the mode of a process down to each process that it starts, so the whole process tree has it, also programs that are not ours, such as a Python interpreter or a resampler, until a program or a library in it sets another one (then item 6 applies).
   - b. Every Rust process of ours sets the mode again as its first step, as a whole value and not in addition to what it inherited. The crash callback sets it once more, because a library in the process may have changed it (setting it only there also kept the record away, measured for the kinds that reach the callback).
   - c. No process of the app starts another one with `CREATE_DEFAULT_ERROR_MODE`.
   - d. The job that holds all processes of the app does not set `JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION`. The limit covers less than the mode.
   - e. The crash callback leaves the end of the process to Windows. So a process ends with the code that its crash has without a callback (measured for an access violation, a stack overflow, heap corruption, `abort` and fast-fails).
2. Supersedes ADR-0013 item 7. There is no WER runtime exception module and no registry value for one. A process that ends by a fast-fail without first reaching the panic hook or the crash callback leaves no dump. The guardian's record of the crash then says that no dump was requested, and it holds the exit code and the last lines of the process's output.
3. Supersedes ADR-0014 item 18. The portable zip writes no registry entries.
4. Supersedes ADR-0011 item 13. Python workers inherit the error mode of item 1, and their bootstrap does not change it. A crash of a Python worker leaves the exit code, its output and what faulthandler wrote into the worker's log, which is nothing for a fast-fail or a C++ exception. It leaves no record of Windows while the mode holds (see Risks).
5. The crash reporters of the web engines send nothing. The Tauri shell creates WebView2 with `IsCustomCrashReportingEnabled` on, and the Electron shell starts its crash reporter with `uploadToServer` off.
6. The guardian reads the error mode of every process in the job twice a second and adds `SEM_NOGPFAULTERRORBOX` where it is missing. Windows documents no call for this. Between two passes, about half a second, a process can be without the flag. (settled on 2026-12-22)

## Consequences

Easier:
- The same rule holds for every process that inherits the mode, and no dialog of WER can hold a child that nobody sees.
- Crash capture keeps nothing in the registry, so there is nothing to clean up after a crash, a moved folder or a version switch.
- The guardian, the programs and the crash folder need no agreement with a DLL that runs inside a process of Windows.

Harder:
- A fast-fail that reaches neither the panic hook nor the callback has no dump. When one has to be found, a developer runs the program under a debugger, which gets a fast-fail before the process ends (https://learn.microsoft.com/en-us/cpp/intrinsics/fastfail). That the error mode changes nothing about it is inferred.
- The Windows event log has no Application Error event of our programs. The guardian's log and record are the only trace.
- A crash whose dump server does not answer has no dump either. Its record names that reason.
- The guardian hosts the dump server and writes the records, so its own crash leaves no dump, no record and no event of Windows. Its log up to the crash is all there is. Only the next start can report it, which makes the sentinel of ADR-0013 (Open questions) more important.
- A version of Windows can refuse the calls of item 6, because they are not documented. The guardian then says so in its log, and a process that sets another mode keeps it.

Risks:
- The engines of the shells set the mode of some of their processes themselves. In the running application the browser process of WebView2 and the main, renderer and network processes of Electron were without `SEM_NOGPFAULTERRORBOX`, and on one of three machines the network process of WebView2 (measured on 2026-12-21 on Windows 10 and Windows 11, before item 6; the browser process had the flag at first in some runs and lost it later). They are without it even if they start with the mode of item 1. The guardian gives them the flag (item 6). Set from outside like this, it kept a fast-fail from leaving a record in all five kinds of process where this was tried. What is left:
   - a. The time between the start of such a process, or a later change of its mode, and the next look of the guardian. These processes of Electron lose the flag at their start. The browser process of WebView2 took it away again within five seconds when it had got it right after its start (once on each of two machines). Their crash handlers take the crashes that a handler can see and keep the dumps on this machine (item 5), but a fast-fail in this time leaves a record of WER (measured without item 6). With item 6 (measured again on 2026-12-22 on Windows 10 and Windows 11), every kind of process of both engines had `0x8003` at every reading, also after it had been started again, and a fast-fail in each kind left no record; the controls without the flag all left one. What stays open is the first half second of a process (see Open questions), which those runs did not reach.
   - b. A change that a process makes to its mode between the two calls with which the guardian reads and writes it. The change is lost. Both calls together took 0.4 microseconds in the median and at most 50 (measured).
- Python and PyTorch replace the mode of the whole process while they load a DLL, and set the old one again afterwards (read in the sources of the pinned versions). A Python worker that crashes in that moment still reaches WER, unless the guardian looked at it just before.
- A driver or a plugin that is loaded into one of our processes can change the mode. The callback repairs it for the crashes that it sees, and the guardian at its next look. A fast-fail before that reaches WER.

## Alternatives considered

- Keeping the module and accepting the record of Windows for fast-fails only. Not chosen: it needs the module, a registry value and their clean-up, and Windows still makes the records that the owner does not want to send.
- The module only while the user has turned on a diagnostic mode. Not chosen: in that mode Windows would again record each fast-fail, and the module and its registry value would have to be built and cleaned up for it.
- The guardian as the debugger of its children. It would see every fast-fail without WER. Not chosen: a debugger stops all threads of a process for each new thread, loaded DLL and exception, which an audio process has to avoid, and some libraries behave differently under a debugger.
- Other means of Windows to write a dump from outside. Not chosen: the LocalDumps of WER need administrator rights and an active WER, and the monitoring of silent process exits is set up for the whole machine.
- `WerSetFlags(WER_FAULT_REPORTING_NO_UI)`, the documented way to hide only the dialog. Not chosen: it keeps the reporting.
- Turning WER off for the user, or listing our programs in `ExcludedApplications`. Not chosen: both are settings of the user that outlive the app, and the list does not stop the diagnostic record.
- Ending the process from the crash callback after the dump. It leaves no record either, but it does nothing for a crash without a callback, and it changes the exit codes of `abort` and of a pure virtual call.
- Asking for a dump before Rust aborts on a failed allocation. Not possible today: the hook for it exists only in nightly Rust, which ADR-0019 item 3 excludes.

## Open questions

- Whether half a second without the flag is short enough for the engines' processes; the main process of Electron can set the mode itself with the documented call (not tried).
- Whether a nested job that holds only third-party resamplers sets `JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION` (ADR-0009). They inherit the mode, but a resampler that sets a mode of its own and crashes before the guardian looks at it (item 6) could still show a dialog of WER and stall a render until its timeout (not tested).
- Whether the mode also stops the reports that WER makes of a window that does not respond and of a removed Direct3D 12 device. Neither was tested.
