# ADR-0002: Supervised multi-process architecture

- Status: Accepted
- Date: 2026-12-06

## Context

UTAI (v1) and UtaiSynthesizer (v2) failed from the same root cause, in opposite directions.

v1 was an Electron shell with one long-lived Python sidecar (FastAPI on uvicorn).
- All 98 route handlers were async, and only 8 calls handed work to an executor. Rendering, model loading and an autosave sent every 500 ms ran on the single event-loop thread. A Stop request waited behind the render it was meant to stop.
- torch/CUDA, a library that loaded third-party VST DLLs, pyworld and faiss shared the sidecar process. There was no faulthandler and no log file.
- When the sidecar died, the shell showed a box with the last 20 stderr lines and quit. Nothing restarted the sidecar.
- Direct children were tied to the shell's lifetime, but grandchildren (training, ffmpeg, plugin editors) could escape it.

v2 moved everything into one Tauri process: WebView UI, Rust backend and in-process ONNX Runtime.
- Release builds used panic = "abort". One NaN that reached `partial_cmp().unwrap()` killed the whole app, and finding it took four rounds of fixes.
- Later releases left a record (panic hook, per-process sentinel, event log read on the next start), but the app still died as a whole.
- Two crashes were seen in real use: the NaN panic, and a window that vanished on the first export (attributed to renderer memory exhaustion after a large IPC payload was JSON-encoded; inferred, not observed). Suspected kills by a DirectML device hang or a GPU timeout were not confirmed, and a kill by commit exhaustion was refuted by v2's own data. In a headless lab test recorded by v2 (not re-run since), registering the DirectML provider in a CUDA build of ONNX Runtime crashed with an access violation.
- Python children for training and conversion were plain children, not in a kill-on-close job, so a crash of the main app process did not end them. Whether a training child then kept holding GPU memory was not tested at runtime; it most likely exited at its next write to the closed pipe.
- Mixing, playback and export ran in the browser's Web Audio, and whole audio files crossed IPC. For a 30-minute clip, the peaks of three processes summed to about 15 GiB (measured separately, not at the same moment; available memory in the same launch fell by 7.59 GB). About five weeks and 68 commits moved playback to windowed streaming. Export and fallback routes still moved whole files when that work was stopped.

Lessons:
1. The problem was never Python versus Rust, or sidecar versus single process. It was the missing supervisor. v1's sidecar ran heavy work on one thread, shared its process with native code, and had nothing outside it to watch, log and restart it. v2 answered silent sidecar deaths by removing the process boundary. That turned "one component dies" into "the app dies".
2. The control plane and the data plane were not separated. v1 put compute into the request loop. v2 put bulk audio into the UI's browser process.
3. Coupling drove verification cost. One v2 integration branch changed about 217k lines, of which roughly 116k to 125k were test and gate code (depending on classification). Any change could reach distant features, so every change needed global verification.

External facts (2026-12):
- On Windows, fast-fail terminations (0xC0000409) cannot be caught by any in-process handler. They include Rust abort, every Rust panic under panic = "abort", allocation failure and CRT abort. Unhandled C++ exceptions end the same way.
- Since Rust 1.100, stable Rust can create a child suspended, place it into a kill-on-close Job Object and then resume it, with no race. If the job allows no breakaway, grandchildren cannot escape it.
- Job Object notifications are best effort. Their abnormal-exit list omits 0xC0000409 and 0xC0000374.
- The error mode is inherited by child processes. With SEM_NOGPFAULTERRORBOX the system does not invoke Windows Error Reporting (WER), and the job limit JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION forces that mode on every process in the job. Either one removes the Event 1000 record and, by inference, the WER runtime-exception-module path. The documented way to hide the WER dialog while keeping reporting is WerSetFlags(WER_FAULT_REPORTING_NO_UI). v2 set only SEM_FAILCRITICALERRORS and SEM_NOOPENFILEERRORBOX and kept WER.
- The DirectML package of ONNX Runtime is frozen at 1.24.4 while the main line is at 1.32.0. Runtime versions therefore become process boundaries (ADR-0010).
- CPython cannot be sandboxed (PEP 578). Luau, QuickJS, Rhai and Wasmtime can (ADR-0006).

## Decision

1. UtaiEditor is a small kernel plus supervised components. Each component runs in its own failure domain. One supervisor process, the guardian, watches all of them.

2. Processes:

| Process | Responsibilities | Constraints |
| --- | --- | --- |
| guardian | The stable launcher executable (UtaiEditor.exe). Job Object, minidump server, child stdout and stderr logs, heartbeat watchdog, restart policy, crash records. Starts updates (ADR-0018). | Starts first, exits last. No GPU, no WebView, very few dependencies. |
| ui | Interface shell (ADR-0015): the shell's main process, plus one renderer process per window (intended; bake-off gate 3 of ADR-0015 checks it). Main window and pop-out windows. | Holds view state only. Can be rebuilt at any time; after a restart it pulls state from core. Receives no audio sample data (ADR-0003) and makes no sound (ADR-0008). |
| core (Rust) | Project document, undo, command journal (autosave, ADR-0007), task scheduling, component registry, settings, log aggregation. | Never loads an ML runtime, a GPU DLL, a third-party plugin or a user script. Runs without a window. |
| audio (Rust) | Device I/O, mix graph, transport, export, preview and audition, metronome, level meters and waveform (peak) data, built-in effects (ADR-0008; device layer in ADR-0020). | Streams render artefacts from disk. Core sends the graph and parameters, never bulk audio. |
| `infer-<lane>` | Inference. One lane per process (lane ids in ADR-0010), each with a private DLL directory; grouped per lane by default (see Open questions). | On demand, restartable. |
| `probe` | GPU enumeration and probes that need a vendor library, and the sacrificial worker that measures a capability on first use (ADR-0010). | Short-lived. Keeps vendor libraries out of core. |
| utau | Built-in resampler and wavtool; bridge to external resamplers, which run as one process per note, also inside the Job (ADR-0009). | On demand, restartable. |
| `python-<lane>` | Training (ADR-0011). | On demand, restartable. |
| `convert` | Conversion of imported pickle-family checkpoints and faiss .index files in the import sandbox (ADR-0012). | One-shot. Low privilege (AppContainer or low integrity level), no network, its own job with memory and time limits. Reads only the quarantined copy and writes only to a new, empty output directory. |
| plugin-host | Third-party CLAP/VST3 effects, one process per instance or grouped by vendor (see Open questions). Per owner decision this is an optional component of the later mixing and extensions phase, CLAP before VST3 (ADR-0004, ADR-0008). | On demand, restartable. Never opens an audio device (ADR-0008). |
| script-host | Sandbox for user script plugins (ADR-0006). | On demand, restartable. |

   This table is the one list of UtaiEditor processes and of worker granularity; other ADRs refer to it. Conditional processes: a device-host process for ASIO drivers is added to this table only if ASIO is ever offered (item 6, ADR-0020); an update helper process may be added (see Open questions). The ui row includes the web runtime's own browser, GPU and utility processes.

   In these ADRs, "host" means the application's own trusted processes, the guardian and core, as opposed to components. The process names plugin-host, script-host and device-host are names of component processes; they are not "host" in this sense. Where a rule concerns another process, the ADRs name that process (for example ui, the shell's main process, audio or a worker).

3. The guardian:
   - is the stable launcher executable and starts updates (ADR-0018). Download and verification may run in a helper process that it starts (see Open questions);
   - creates one top-level Job Object (kill-on-close, no breakaway) and puts every child into it before the child runs (create suspended, assign to the job, resume); any per-worker job is nested inside it;
   - hosts the minidump server (ADR-0013);
   - reads each child's stdout and stderr on dedicated threads into per-process ring log files;
   - runs the heartbeat watchdog, the restart policy and the crash records. Their values, the crash budget and the fallback rule are set in ADR-0013;
   - sets the error mode at start, before it starts any child; the error-mode and job flags are owned by ADR-0013;
   - when the shell's main process is gone (the whole ui), shows a minimal native report window and starts the UI again; playback and a running export continue meanwhile (an export is a task owned by core, not by the UI), and the report window offers Stop. This is the one statement of the policy for a UI death; other ADRs refer to it.

4. Core is a separate process from the UI, for three reasons:
   - Headless operation. Core needs no window. End-to-end tests drive the real core, so verification follows the real program path. Command-line batch render and export come with it.
   - Replaceable shell. Windows uses the shell chosen in ADR-0015. A community Mac port replaces the shell and leaves core unchanged.
   - Recovery. If the UI dies, the document survives in core. If core dies, replaying the command journal restores the document up to the last command (ADR-0007).

5. A worker death is a failed task plus a diagnostic that the user can see (ADR-0003, ADR-0013). It never closes the app.

6. Third-party plugins, resamplers, ML and GPU runtimes, custom operators and other extension code run only in worker processes, never in guardian, core, audio or ui (ADR-0004). This includes audio drivers outside the system audio stack. ASIO is not offered before recording exists; if it is ever offered, its drivers run in a separate device-host process, never in the audio process (ADR-0020).

7. Control and data are separate planes. Process-to-process control messages carry commands and state only; bulk data moves through files or shared memory, and audio sample data never reaches the UI (ADR-0003).

8. Prototype gate. Before the topology is final, the crash drill of the prototype phase (ADR-0013) kills each process in turn and injects faults. Expected outcome per killed process:
   - a worker, script-host or plugin-host: the UI stays, and the affected task fails with a visible diagnostic;
   - audio: the UI stays, and the outcome of ADR-0013 item 25 holds;
   - core: the UI stays, core restarts and replays the command journal, and no committed command is lost;
   - ui (the shell's main process): the outcome of item 3 holds. The restarted UI pulls state from core. Held audition voices go silent as ADR-0008 item 26 sets out. The audio process is not restarted.

   In every case no document state is lost and the user sees the cause. The guardian case is listed under Open questions. If the gate fails, the topology changes through a new ADR.

## Consequences

Easier:
- A crash in a worker, or in the UI, no longer ends the session. The document stays in core.
- A UI crash does not stop playback or a running export (item 3).
- Runtimes with conflicting versions or DLL sets (for example the dml lane and the cuda13 lane, ADR-0010) can coexist, because each lane has its own process.
- Changes are verified per component behind versioned contracts, so the scope of a change follows from the structure, not from memory.
- End-to-end tests and batch tools use the real core without a window.

Harder:
- More processes and one more IPC layer (ADR-0003). Startup, logging and debugging span several processes; core aggregates the logs.
- Each process boundary maps to a recorded failure: the v1 sidecar deaths, the v2 panic under abort, the DirectML access violation (in a headless lab test) and the renderer memory exhaustion (inferred cause). The extra processes are the price of isolating these failures.
- State that the UI shows must come from core. Each window is intended to have its own renderer (item 2), so windows share state only through core.
- An audio-process death stops playback until audio restarts, and it fails a running export.
- Per-process memory overhead is not yet measured. It must fit the memory targets: UTAU on an 8 GB machine, the AI chain on a 16 GB machine.

Risks and how we watch them:
- If the guardian itself dies, kill-on-close ends every child by design. The guardian is kept small, with few dependencies.
- The guardian must stay small with very few dependencies, while updates need network access, signature checks and hash checks (ADR-0018). Running download and verification in a helper process that the guardian starts would keep that code out of the guardian; this is an open question.
- Unverified: whether the WebView2 runtime (msedgewebview2.exe and its sandboxed children) and crashpad-style crash handlers work inside a kill-on-close Job without breakaway. The prototype gate must test this for each shell candidate (ADR-0015 gate 13) before the topology is final.
- Job notifications alone would recreate silent deaths, because they are best effort and omit fast-fail codes. ADR-0013 classifies every exit from the exit code.
- Security tools may flag a process that opens sibling processes and writes dumps (unverified). Watch for this in field reports.

## Alternatives considered

- One process for everything, as in v2. Not chosen: one failure domain. A single panic under panic = "abort" ended the app, and in-process handlers cannot catch fast-fail.
- UI plus one unsupervised backend process, as in v1. Not chosen: native code and heavy compute shared one process, and nothing watched, logged or restarted it.
- UI plus one supervised backend that holds the document and all runtimes. Not chosen: a native fault in any runtime still loses the document process, and runtimes with conflicting versions cannot share it.
- Core inside the shell's main process. Not chosen: no headless operation, no shell replacement for a Mac port, and a shell crash takes the document with it.
- Core acting as the supervisor. Not chosen: core is large, and under kill-on-close a supervisor death ends everything. The supervisor must be minimal.
- A sandbox process per model or per plugin for all workers. Not chosen as the default: inference is grouped per lane to save memory. For plugin-host, one process per instance remains allowed.
- ASIO drivers loaded into the audio process as an exception to item 6. Not chosen: third-party driver code would share the failure domain of all playback (ADR-0020).

## Open questions

- Which process starts the on-demand workers: the guardian at core's request, or core itself inside the Job? Which process owns their heartbeats?
- Whether every worker gets a nested job of its own, including the Python workers (ADR-0011). The conversion sandbox (ADR-0012) already needs one for its memory and time limits, because job limits apply to every process in a job. One research report proposes a job per worker, so that a hung worker's whole process tree can be ended without touching others. Jobs can nest since Windows 8; in nested jobs the most restrictive limit applies, and terminating a job also terminates its child jobs.
- Worker granularity: (a) within a lane, one Python worker per component or several components of one lane in one worker (ADR-0011); (b) whether models of different backends share one `infer-<lane>` worker (ADR-0004); (c) whether third-party plugins run in one plugin-host process per instance or one per vendor (ADR-0004). Inference is grouped per lane by default.
- ADR-0013 owns the error-mode and job flags, the restart policy values (crash budget, backoff and fallback), the panic strategy of each Rust process and the report of a guardian death; the parts still open are listed there.
- What the prototype gate expects when the guardian itself is killed. By design every child then ends, so "the UI does not vanish" cannot hold for that case.
- The macOS equivalent of a kill-on-close job without breakaway. Research names process groups and parent-death watches.
- Whether update download and verification run in a helper process that the guardian starts, and how the launcher itself is updated, are open in ADR-0018.
- What happens to playback and to a running export when core dies. Item 8 states the core case for the document only (journal replay). An export is a task that core owns (item 3) and the audio process runs; whether it continues, is taken over by the restarted core, or ends as failed or lost is not stated (the difference between failed and lost is open in ADR-0003). Whether the UI can still control playback and audition while core restarts depends on ADR-0003's open question on a direct UI-to-audio path.
- The quit sequence: which process starts a normal quit, how core flushes the command journal (its relation to the saved project file is open in ADR-0007), the order in which the guardian stops audio, core and the workers, what a quit does while an export runs, and how the guardian tells a quit from a UI death under item 3. ADR-0013 item 12 separates a clean exit from the other process ends, and ADR-0013 item 13 applies item 3 when the shell's main process dies. The removal of the WER value at a clean exit is part of that order (ADR-0013 item 7c).
- Whether a UI start that the shell refuses because its pin check failed (ADR-0015 item 8) is final, so that the guardian does not start the UI again under item 3. Related: ADR-0018 item 15 rolls back automatically when a new version fails its start-up self-check (whether the pin check is part of that self-check is not stated), and the crash budget that would end a restart loop is open in ADR-0013, which also owns how such an exit is classified.
- How the Stop that the guardian's native report window offers (item 3) reaches the audio process while the UI is gone: the guardian sends it to audio directly, or passes it through core. No ADR names the path. The prototype phase builds both and compares them, for example by the time from pressing Stop to silence in a loopback capture.
- What happens when a second guardian starts from an app root whose guardian is still running: for example, whether the second start is refused with a visible message or hands over to the running instance, and how the running instance is detected. Two guardians on one app root would share its data root by default (ADR-0014 item 1) and the one HKCU value of ADR-0013 item 7, which the guardian deletes at its clean exit after every registered child has exited (ADR-0013 item 7c), so the clean exit of one guardian could remove it while the other still runs (inferred).
- When a command counts as committed in item 8 ("no committed command is lost"). ADR-0007 item 9 recovers the document up to the last recorded command, but no ADR says at which point a command is committed or when the UI learns of it. One candidate: core confirms a command to the UI only after it has appended the command to the journal and flushed the journal to durable storage. The prototype phase measures the time each flush takes.
