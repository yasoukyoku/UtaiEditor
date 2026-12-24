# ADR-0003: IPC protocol

- Status: Accepted
- Date: 2026-12-06

## Context

ADR-0002 splits UtaiEditor into a guardian, ui, core, audio and on-demand workers. These processes need one way to talk to each other. UTAI (v1) and UtaiSynthesizer (v2) each show what goes wrong without one.

v1 (UI to Python sidecar over unauthenticated localhost HTTP and WebSocket):
- Request handlers ran compute on the single event-loop thread. Health checks, progress and even Stop waited behind a render.
- Liveness was checked only at startup (a readiness probe every 500 ms for at most 60 s). After that there was no heartbeat, and frontend requests had no timeouts, so a wedged backend made the UI wait forever.
- Stop killed only one renderer subprocess; in-process work kept running.

v2 (Tauri invoke inside one process, plus Python sidecars):
- 149 commands were routed by string name. Errors were flattened to strings, and the frontend found error codes by substring match against 485 entries. Contract drift was caught only by regex scans of the source.
- The shell's IPC chose its transport at run time, and the app could not pin it. A large binary payload fell back, without notice, to a path that JSON-encoded it as a number array. 106 MB of PCM became about 400 MB of string in the renderer.
- Whole audio files crossed IPC between the backend and the browser-based audio engine.
- The training sidecar spoke JSON lines on stdout. Its known failures were recognised by matching stderr text, and its 15-minute hang watchdog only warned. The model converter's raw stderr, including untranslated text from its own code, was shown to users, and the training sidecar sent free-text messages over its protocol.

The general lessons: the control channel must not do compute or carry bulk data; audio sample data has no reason to reach the UI at all; every long operation needs an identity, progress, cancellation and a guaranteed end state; errors need a typed contract shared by every language; and protocol traffic must not share a stream with free-form output.

External precedents (2026-12):
- JSON-RPC 2.0 is transport agnostic, supports notifications (no id), and reserves error codes -32768 to -32000.
- LSP 3.17 frames JSON-RPC messages with a Content-Length header, exchanges capabilities in its initialize request, and passes the parent process id so that a server can exit when its parent is gone.
- The Jupyter messaging protocol 5.5 has separate control and heartbeat channels, so control messages do not queue behind execution. Both sides should allow unknown message types and extra fields.
- A 2023 gRPC maintainer thread said there was no bandwidth for a Windows named-pipe transport (a 2019 statement was seen only in a search snippet; later AF_UNIX support on Windows is unverified).
- iceoryx2 0.10.1 offers zero-copy shared-memory IPC; Windows and macOS are tier 2.
- The GPL FAQ treats pipes, sockets and command-line arguments as normally separating programs, but says that using shared memory to communicate complex data structures is "pretty much equivalent to dynamic linking".
- WebView2 can create a shared buffer (CreateSharedBuffer) and post it to script with read-only access. Script receives a plain ArrayBuffer, not a SharedArrayBuffer, so Atomics are not available. A script write to a read-only buffer crashes that renderer. Microsoft documents that the buffer's file-mapping handle may be duplicated into another process; whether that process can map it writable is not documented.
- Tauri documents that its event system "is not designed for low latency or high throughput situations", and describes its Channel as "designed to be fast and deliver ordered data". Whether a Channel carries raw binary is not documented.
- No API was found that maps native shared memory into an Electron or WKWebView renderer (unverified).

## Decision

1. One protocol between every pair of UtaiEditor processes (guardian, ui, core, audio and our workers): JSON-RPC 2.0 messages with LSP-style framing (a Content-Length header, then the JSON body), over named pipes. Third-party executables keep their own interfaces (for example the UTAU resampler command line, ADR-0009). Renderer script cannot open a named pipe, so a renderer reaches the protocol through the shell's main process (ADR-0002). That hop inside the shell carries the same generated message types (item 10), never hand-written string-named commands. The one exception is the clock and meter record of item 7b, whose binary layout is defined in the same single source. How the renderer reaches the protocol in detail is open (see Open questions).

2. Capability and version negotiation happens when a connection opens. Each side states its protocol version and capabilities. A version mismatch or a missing capability is never silent: it is logged and shown (ADR-0013). Whether a mismatch refuses the connection or disables features is part of the compatibility rules under Open questions. Which version axis a component's manifest range constrains (protocol version, host API version or script API version) is defined in ADR-0004.

3. Connections carry heartbeats. Heartbeat loss is acted on by the guardian's watchdog; which process receives each worker's heartbeats is open (ADR-0002). The interval and timeout values are set in ADR-0013.

3a. Heartbeats of core, the audio process and the shell's main process travel on the protocol connection between that process and the guardian. No large reply travels on it, each connection is read by a thread of its own, and a sender never waits for the pipe. The guardian tells in its log the longest silence of each process. (settled on 2026-12-22)

4. Protocol messages and heartbeats travel on named pipes of their own, never on stdout or stderr; whether the heartbeats of Python workers get a dedicated channel is open (see Open questions). Each child's stdout and stderr are drained continuously on dedicated threads into rolling logs, as ADR-0002 assigns to the guardian, so a full pipe can never block a child.

5. Every long operation is a task:
   - it has an id, reports progress, and can be cancelled;
   - it always reaches a terminal state: completed, failed, cancelled or lost;
   - core owns task scheduling (ADR-0002);
   - when a worker dies, its running tasks end as failed, with a diagnostic: which process died, its exit code decoded as NTSTATUS, the last log lines and the dump location (ADR-0013);
   - a process that exits with code 0 without reporting completion is a silent exit and counts as a failure (ADR-0028 classifies every process end).

5a. A cancel is a request to the process that runs the task. Once that process has accepted it, the task can leave no result. If its end is not reported within 10 seconds after that, core ends the task as cancelled, or as failed if core cancelled it by itself. (settled on 2026-12-23)

5b. A task is failed when it ended without a result and the reason is known; it always carries an error. It is lost when core can no longer tell how it ended, so the result can be there or not. (settled on 2026-12-24)

6. The control channel does no compute and carries no bulk data. Requests on it carry commands and state. Compute runs in tasks, never in the handler that serves the channel.

7. Bulk data (audio, features, tensors, render artefacts) moves only by reference: a path to a file or a reference to shared memory. It is never embedded in a message. Files passed by reference follow the atomic-write rules of ADR-0014.

7a. Audio sample data never crosses any channel to the UI. The audio process opens audio files itself. The UI receives only control messages, metadata, peak and spectrogram tiles, and the clock record with meter values (item 7b). Peak and spectrogram tiles are content-addressed files. The shell serves them to the UI through a URI scheme that returns only tile content types and refuses audio types and PCM-sized bodies. Both the named-pipe protocol and the hop inside the shell enforce a maximum message size; an oversized payload is an error and is never re-encoded without notice. CI checks this: it counts IPC bytes by message type while it plays, seeks and exports a project with 1 GB of stems. Audio payload bytes must be 0, and control traffic stays below a small fixed rate (64 KB/s as the working figure, to be confirmed by the prototype). The rule that all audio is native and the UI makes no sound is owned by ADR-0008.

7b. Clock and meters to the UI. The audio process publishes a small, versioned clock record and meter values (ADR-0008). On WebView2 the record lives in shared memory: the shell creates it with CreateSharedBuffer and posts it read-only to every window. Script sees a plain ArrayBuffer, so the reader checks sequence numbers and a checksum, retries at most 3 times, and otherwise keeps the last good record. Where no shared memory reaches the renderer (Electron, a macOS shell), the same record arrives as a binary message on every change, plus a repeat of the record at 20 Hz, so that a stalled or dead audio process shows up. Tauri's JSON event system is not used for it. Discrete events that must not be lost (transport.stateChanged, device.changed, render.phraseState, product.ready, peaks.ready) travel as JSON-RPC notifications. Two points are unverified and are checked in the shell prototype: whether the audio process can map the duplicated buffer handle writable (research names a fallback: the shell copies an audio-owned mapping into the buffer), and whether a Tauri Channel carries raw binary.

8. Components under the AGPL (the separately distributed SoVITS component) use this protocol for their control messages, within the licence boundary that ADR-0017 item 4 sets.

9. This ADR owns the wire format of errors. Across a process boundary an error travels as `{code, params, englishDetail}`: a code from the one error-code table shared by Rust, TypeScript, Python, components and scripts (ADR-0013), its parameters, and an English detail text. User-facing texts come from the message catalogue (ADR-0016), never from englishDetail. A Python traceback travels inside englishDetail (or as a log reference); it is shown only in diagnostics and logs. Raw stderr and raw third-party messages go to the logs only. Data identifiers in messages are never translated strings.

10. Message definitions have one source. Rust and TypeScript types are generated from it; neither side writes message types by hand.

11. Per owner decision, the protocol definitions are licensed MIT OR Apache-2.0, like the SDK and examples (ADR-0017).

## Consequences

Easier:
- A worker crash or hang arrives in core as a typed event with a task id, not as a missing reply.
- Contract drift between Rust and TypeScript becomes a build error instead of a substring mismatch at run time.
- Out-of-process components can be written in any language that speaks JSON-RPC over a named pipe, which is what extension tier C needs (ADR-0004).
- Logs stay clean: protocol traffic and free-form output never share a stream.
- The same protocol serves headless tests and command-line tools that drive core (ADR-0002).
- A build in which audio sample data reaches the UI fails CI (item 7a), so the v2 memory failure cannot return unnoticed.
- Every window reads the same clock record, and the UI code that reads it is the same for both delivery paths.

Harder:
- JSON costs parsing time and size. This is acceptable only because bulk data never travels inline.
- Schema tooling must be built and kept in CI from the start, and so must the IPC byte count of item 7a.
- Data passed by reference needs clear ownership and cleanup of the referenced files and shared memory.
- The named-pipe transport is Windows-specific. A Mac port needs another transport under the same framing.
- The clock record has two delivery paths. Where no shared memory reaches the renderer, each window gets a binary message per change plus a 20 Hz repeat of the record.
- Every UI command takes one extra hop through the shell's main process (item 1).

Risks and how we watch them:
- Bulk data sent inline by mistake would repeat the v2 memory failures. Item 7a enforces a maximum message size; its value is still open.
- A heartbeat thread can be starved by a native call that holds the Python GIL, which would cause false hang kills. The timeouts set in ADR-0013 must allow for this.
- A script write to the read-only shared buffer crashes that renderer, so the reader must never write to it.
- The WebView2 reference pages for the shared buffer carry a "no longer being maintained" banner (pages updated 2026-11-22); whether this affects the API is unverified. The shell prototype checks it, and the binary-message path of item 7b is the fallback.
- Shared memory that carries complex structures could make a copyleft component and the GPL-3.0-or-later application code (ADR-0017) one program under the GPL FAQ reading. The licence boundary of ADR-0017 item 4, which item 8 points to, rules this out for AGPL components. ADR-0017 item 9 calls for a legal review of the separation design before launch.

## Alternatives considered

- Localhost HTTP and WebSocket, as in v1. Not chosen: needs a port and authentication (v1 had none), has no task model, and v1 showed control requests waiting behind compute.
- The shell framework's own command bridge with string-named commands, as in v2. Not chosen: untyped, only connects a renderer to the shell's main process, errors became strings, and large payloads were silently re-encoded.
- JSON lines on stdout, as in v2's training sidecar. Not chosen: any library that prints to stdout corrupts the stream, and failures were detected by matching text.
- gRPC with Protocol Buffers. Not chosen: Protobuf has good compatibility rules, but a 2023 gRPC maintainer thread said there was no bandwidth for a Windows named-pipe transport (later AF_UNIX support on Windows is unverified), and the strongest precedents for supervised out-of-process protocols were LSP and Jupyter.
- Shared-memory IPC for all traffic (for example iceoryx2). Not chosen: the control plane does not need zero copy, Windows support is tier 2, and shared complex structures raise the licensing concern above. Shared memory remains available for bulk data by reference and for the clock record.
- Playback positions as JSON-RPC notifications at a fixed rate, or through Tauri's JSON event system. Not chosen: research lists head-of-line blocking behind large replies on the same pipe, wake-up jitter in three processes (audio, core and the UI), JSON parsing in every window on every frame, core sitting in a real-time path, and a backlog of stale positions in a busy UI. Tauri documents that its event system is not designed for low latency or high throughput. The position that the audio process tells core (`transport.position`) is no part of this: no window gets it, and core uses it only after the audio process has ended, so nothing that sounds or moves waits for it.

## Open questions

- Which schema language and generator form the single source of message definitions? Python workers also speak the protocol; are Python types generated from the same source?
- How `{code, params, englishDetail}` maps onto the JSON-RPC error object, whose numeric code field reserves -32768 to -32000.
- Whether Python workers need a dedicated channel for control messages and heartbeats, as in Jupyter, or share the protocol pipe with a reader thread that is never blocked by compute.
- What follows a cancel (item 5a) that a worker does not carry out. Research suggests a hard kill of the worker after a deadline. Research also suggests latest-wins coalescing of automatic re-renders.
- Compatibility rules for message evolution: whether unknown fields and message types are allowed, as Jupyter recommends, and whether a version mismatch refuses the connection or disables features.
- Named-pipe access control: per-run pipe names, the pipe's access list, and rejection of remote clients.
- How the web renderer reaches the protocol, which depends on the shell chosen in ADR-0015. Renderer script cannot open a named pipe, so every UI command passes through the shell's main process. The prototype measures that hop, and it counts against the audition latency budget (ADR-0008). Also open: whether latency-critical ephemeral commands (transport, audition, scrub, preview, A/B) use a direct UI-to-audio pipe that core brokers, or always go through core. Research notes that a direct pipe is faster and keeps working while core restarts, and that going through core keeps one control point.
- The mechanism and ownership rules for shared memory, and the per-block audio exchange with plugin-host (ADR-0002, ADR-0008; research points to shared memory plus named events).
- The values of the maximum message size and of the control-traffic limit of item 7a (64 KB/s as the working figure, to be confirmed by the prototype).
- The transport for a macOS port.
- How a stalled clock publisher becomes visible on the shared-buffer path of item 7b without false alarms. The binary-message path repeats the record at 20 Hz for this; on the shared buffer the reader only keeps the last good record. Publishing follows device periods (ADR-0008 item 18), so while no stream runs (for example after a device loss or during sleep, ADR-0020) nothing is published, and while the transport is stopped or held the record may not change.
- What the control-traffic limit of item 7a counts: whether the clock and meter stream of item 7b and the peak and spectrogram tiles count toward it, or each gets its own budget per window, so that both shells are measured alike. On WebView2 the clock record costs no message bytes, while on the binary-message path each window gets a message per change plus a 20 Hz repeat. The values belong to the open question on the maximum message size and the control-traffic limit above.
- How the shell's main process obtains the clock record of item 7b from the audio process on the binary-message path (Electron). Item 7b says only that on this path the record arrives in the renderer as a binary message, and a renderer reaches the protocol through the shell's main process (item 1); no item says how that process gets the record from the audio process. Node's core modules appear to offer no way to open a named file mapping on Windows (unverified). Candidates: (a) audio sends the record on every change as a binary frame in the layout of item 1's one exception, over a dedicated pipe that only the shell's main process connects to, so that it does not queue behind large replies on the protocol pipe; (b) a Node-API native module in the shell's main process maps read-only the audio-owned mapping that item 7b names as a fallback, which adds a native dependency that ADR-0019 pins like any other, and whether such a module loads in the pinned Electron is unverified. The prototype phase measures both for latency, bytes per window and their share of the control traffic of item 7a (see the question above on what that limit counts).
