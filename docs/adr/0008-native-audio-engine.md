# ADR-0008: Native audio engine

- Status: Accepted
- Date: 2026-12-06

## Context

UtaiEditor plays, previews and exports mixes of rendered vocals and audio tracks. Windows comes first (Windows 10 22H2 and Windows 11), and a community macOS port must stay easy.

Lessons from UTAI (v1):

- Playback ran in Web Audio, and export ran in a separate Python mixer. Export ignored audio-track effects, used only the first part's volume and pan, and honoured only the first tempo.
- Every render was peak-normalised to 0.95, so editing one note changed the level of the whole track.
- Plugin rendering and several effects ran in process, through a native library inside the Python backend. Any native fault there ended the backend. A segfault in that library's delay effect is on record; v1 worked around it by replacing the effect. Plugin editors already ran in separate processes, but the editor process opened the default audio device itself, a second audio output beside the main one.
- v1's audio merge and effect tools (including VST) are covered by this mixer and its effects. Video input and output, which would need an ffmpeg-like dependency, can only come later as an optional component.

Lessons from UtaiSynthesizer (v2):

- There was no native audio output. Mixing, scheduling, playback and export ran in WebView2 Web Audio, and export used an OfflineAudioContext. Both ran on Web Audio, but export used its own mix path (below). One engine for playback and export is the right idea; the browser was the wrong base.
- The evergreen WebView2 runtime updated itself underneath the application, so its version could never be pinned. The related commits of the work against the browser engine run from 2026-05-18 to 2026-11-30. The owner stopped the browser-audio work on 2026-12-05, and its open items were handed to this project on 2026-12-06.
- Browser audio changed between browser versions in ways the application could not control. Between WebView2 155 and Edge 156 the 32-channel limit flipped and Vorbis output changed. The browser's PCM decoder moved from FFmpeg to Symphonia in the same step; that switch, and float resampling, measured bit-identical on 178 test keys. The Edge 158 web-platform notes list incremental rendering for OfflineAudioContext, the API v2 exported with. On 158, exporting a WAV with a real SMV0 chunk and very short audio hung for 65 s and preview hung for 35 s, while 157 was fine; the cause inside the browser is unverified.
- The shell IPC chose its transport at run time. A large raw-body request could fall back without notice to postMessage with a JSON number array (inferred from the shell framework's source). On the first real export the window vanished without a report; the cause is attributed to renderer memory exhaustion (inferred, not observed).
- For a 30-minute clip, the separate peaks of three processes summed to about 15 GiB. They were not measured at the same moment; in the same launch, available memory dropped by 7.59 GB.
- v2 created its AudioContext without a sample rate, so playback ran at the device rate. A 96 kHz device doubled the memory of decoded 48 kHz stems, and a Remote Desktop session ran at 44.1 kHz.
- About five weeks and 68 commits moved playback to windowed streaming from disk. Export and the fallback route still moved whole files when that line of work was stopped. Export also used its own mix path, separate from playback, and refused projects over 3600 s.
- The browser transport had defects that an engine-owned transport must exclude: audio that started after a later stop, silence after a reschedule during playback, a live mute overridden by automation, a zero-length fade that became a step, and a one-sample full-level spike at about 6% of crossfades, caused by event times rounded up to the next sample. Playback also ran on two clocks: the UI drew the playhead from its own frame clock while audio ran on the browser's audio clock, and output latency was never applied. The playhead drifted and jumped.
- Preview ran in its own AudioContext beside playback; an earlier design that opened a context per decode reached about 6 contexts with about 800 MB retained. Review found 7 races in audition ownership. The renderer main thread had long tasks of 175 to 201 ms and autosave flushes of 377 to 564 ms.
- Native audio code also ended v2. A SoundFont parser asserted on input that was not RIFF, and the sampler panicked on bad files; under panic = abort the whole application vanished. Native code moves the fault surface; it does not remove it.
- In a deliberately overloaded test run (40 sources, CPU throttle, 300 ms read delay per block), playback stalled for around 11 s. On 2026-11-20 the owner accepted the buffered stall by ear and rejected the variant that went silent.
- From this the owner set a rule in v2: an occasional loading pause during playback is acceptable, silence is not, and export must be continuous. The owner then stopped the browser approach in favour of a pure Rust rebuild. For this project the owner leaves the implementation language open, as long as nothing depends on a runtime that cannot be pinned (ADR-0019); Rust is the choice made on that basis.

The owner's principle for this project is to never depend on anything that updates itself and cannot be pinned (ADR-0019). The owner suggested on 2026-12-06 that audio playback be native. The further measures (all other audio native, no browser audio API in UI code, probes of the system audio stack) were adopted under that principle; the owner may veto them. The engine details below and the device layer in ADR-0020 were chosen on research evidence and reported to the owner, who may supersede them with a new ADR.

External facts (as of 2026-12):

- No maintained Rust DAW core is ready to adopt. Firewheel has a compiled graph schedule without mutexes, but no disk streaming and no documented offline render. SoundCraft states that its realtime and offline paths share one mix engine. Kira, FunDSP and rodio are game or DSP libraries.
- The facts about WASAPI, cpal, the wasapi crate and ASIO are in ADR-0020.
- Symphonia 0.6.1 decodes most common formats without ffmpeg. It has no Opus, HE-AAC or WavPack decoder. Its RIFF source contains no RF64 or W64 code, so these WAV variants for files over 4 GB are very likely unsupported (not run-tested).
- opus-rs (BSD-3-Clause) is a pure Rust Opus codec. Its first release was on 2026-02-28; it is still at 0.1.x with 40 releases since, and its interop claims are self-reported. The opus crate binds the C libopus through opusic-sys. FLAC has a pure Rust encoder. Every MP3 encoder found is LGPL.
- rubato, the resampler, had four major releases in 2026 and selects SIMD paths (AVX, SSE3, Neon) at run time.
- For built-in DSP, maintained crates exist for biquad filters, EBU R128 loudness and FunDSP (EQ, limiter, reverb). No maintained, permissively licensed compressor crate was found.
- OpenUtau holds playback with the playhead frozen when audio is not ready, except in loop playback, where it plays on in silence. Its failed phrases play as silence and never block playback.
- RealtimeSanitizer works only on Linux, macOS and iOS.
- CLAP is MIT, and the VST3 SDK is MIT since 3.8 (2025-10). Bitwig, REAPER and Carla host plugins out of process. Synchronous per-block hand-off to another process costs context switches inside the block deadline. Embedding a plugin window from another process works on Windows but is fragile; floating windows are portable.

## Decision

### Process and threads

1. The audio engine is native and written in Rust (the libopus fallback of item 31 is a pinned, vendored C build). It runs in its own `audio` process (ADR-0002). It owns device I/O, the mix graph, the transport, export, preview, audition, the metronome, level meters, waveform data and the built-in effects.
2. The engine reaches the system audio API (WASAPI on Windows, CoreAudio in a macOS port) only through its own device layer, which ADR-0020 defines. No browser engine sits in the audio path.
3. The UI makes no sound; all audio is native. UI code uses no browser audio or media decoding API: no Web Audio, no sound from audio or video elements, no decodeAudioData, no MediaSource. This ADR owns that rule. ADR-0023 item 3 lists the lint rules that enforce it (the detailed audio and media rules are in `docs/dev/ui-audio-lint.md`), and ADR-0015 forces every webview muted.
4. Core sends the graph and parameters to the engine. It never sends bulk audio, and audio sample data never reaches the UI (ADR-0003). The engine opens files itself and streams render products from disk.
5. The device thread copies finished blocks from a preallocated lock-free single-producer, single-consumer ring and updates atomics. The live bus (item 22) is the one stated exception.
6. A render thread fills the ring. An IO thread prefetches windows of audio from disk. Thread scheduling (MMCSS, power throttling) is set by the device layer (ADR-0020).
7. Real-time rules. The device thread does no heap allocation or free, takes no lock, writes no log line and does no file or IPC I/O. Retired objects travel back on a return queue and are dropped on a non-real-time thread. The rules cover dependencies too: the log crate's static maximum level compiles out the trace! calls in the wasapi crate's per-period functions. CI runs the callback under assert_no_alloc with a Trace-level logger installed, and macOS CI adds RealtimeSanitizer. A lint forbids log macros and std::sync locks in the real-time module.
8. Glitches are counted, never logged from the device thread. The counters cover engine underruns, suspected device starvation (GetCurrentPadding is 0 at callback start), clock discontinuities (IAudioClock against QPC differs by more than one period) and stream rebuilds by reason (ADR-0020). A reporter thread publishes the changes at 10 Hz, with project positions, to the UI status and the log; their error codes are in ADR-0013. The same counters, plus bytes per pool, read-ahead fill and callback time, are available through a stable API that works without a UI or debugger attached.

### One render function

9. Playback, export and preview call the same render function.
10. Export runs the same graph offline, faster than realtime and with no device. It pulls every block and waits for it, and streams the result block by block into the encoder. Continuous export therefore holds by construction, not by testing luck. Export writes at the requested bit depth with no length cap and reports progress as rendered frames over total frames. Its output is bit-identical with and without injected render delays.
11. Export writes under a temporary name next to the target and renames the file on success. A failed or interrupted export leaves no file that looks complete.
12. Under realtime overload, playback may pause while audio loads; it never plays silence in place of audio that is not ready. This follows the rule the owner set in v2. Export is not affected, because it runs offline.
13. Hold. The render thread keeps a render-ahead ring, starting at 2 s and tuned by measurement. When the playhead reaches audio that is not ready, or the ring underruns, the transport enters Hold: output fades to silence in at most 5 ms, the playhead stops, and the UI shows the reason and the render progress at the playhead. Playback resumes with a fade-in from exactly the held sample once a prefill, starting at 500 ms, is ready. It never skips ahead and never repeats stale buffers. Hold applies during loop playback too. The reason shows at once in the transport; after 3 s of Hold it escalates to a prominent warning. Holds caused by device events (the loss of a specifically chosen device, an exclusive takeover, sleep, or a recovery that gave up after its retries) follow ADR-0020 and never resume by themselves.
14. A failed phrase never plays as unexplained silence. Its region is marked failed with the reason, the status shows the failure count, and playback continues past it.
15. Invariant, checked in test builds: whenever the transport is Playing, output has been digital silence for more than 300 ms and the timeline expects sound, a visible reason is active (Hold, a failure or a device event; ADR-0020). Silence added after the engine (session mute, volume 0, ducking, a per-application redirect, hands-free) is detected and shown by ADR-0020 items 17 and 18.
16. The transport is a state machine owned by the engine, with a serialised command queue and sequence numbers. No start runs after a later stop. The engine sample counter decides the end of content. Loading a project tears down every voice of the previous one synchronously.
17. Graph, parameter and clip edits take effect at block boundaries during playback without stopping the transport, and become audible within 2 blocks. Engine code ramps gain, pan and mute sample-accurately with a defined minimum ramp, so no change is a zero-length step. A live user change has a defined priority over automation. Event and fade positions are integer samples.

### Clock

18. The engine sample counter is the only clock. After each device period, a publisher thread (not the device callback) reads the device position and its QPC stamp (IAudioClock::GetPosition on Windows). It publishes a versioned record: state, epoch, anchor timeline frame, anchor system time, rate, loop bounds, tempo-map revision, latency and counters. The anchor is the timeline frame audible at system time T, so output latency is included by construction. A user output-latency offset (ADR-0020) is added on top for Bluetooth and similar devices; whether IAudioClock includes Bluetooth link latency is unverified.
19. When the stream is rebuilt, the base frame is remapped so that the playhead stays continuous. The playhead never moves backwards within an epoch except on an explicit seek. Meter values are tagged with the timeline range of their block and released only when that block is audible. The UI extrapolates the playhead from the record, which reaches it as described in ADR-0003, and never derives audio time from its own clock.

### Sample rate

20. The engine processes at the project sample rate, which is a property of the document (ADR-0007). A pinned resampler (rubato, exact version; ADR-0019) is the only resampler between the engine output and the device, so the device rate never changes the project output. Export never passes through the device resampler. Test: the engine output before the device resampler is bit-identical on 44.1, 48 and 96 kHz devices.

### Voices: preview, audition, metronome

21. The engine opens one device stream. Preview, audition, metronome and transport are voices or buses inside one graph, and each belongs to an owner token; the last request wins. When a new owner starts, the previous owner's voice goes silent. Decodes can be cancelled, and a missing or deleted file produces a typed error for its owner only.
22. Live bus. Note audition, scrubbing and piano-key preview are mixed at device-callback time through a live bus that bypasses the ring's fill-ahead. It uses preallocated voices and a bounded voice count, and nothing is decoded in the callback. This is the stated exception to item 5; the real-time rules of item 7 still apply. Target: first sound within 30 ms p95 after pointer-down, on a wired default device in shared mode. The measurement includes the hop from the renderer to the shell and is taken at the Windows shared-mode engine mix (what WASAPI loopback captures), with the device class recorded.
23. The engine releases a held audition voice when no keep-alive arrives within a timeout. The keep-alive is sent from the shell's main process (ADR-0002) or a worker thread, not from the renderer main thread. If it ever comes from the main thread, the timeout must exceed the measured long-task p99. A keep-alive sent by the shell's main process stops as soon as the renderer that holds the audition is gone.
24. The metronome is a click generator in the engine, placed sample-accurately from the tempo and meter maps (ADR-0007). It plays on a monitor bus that is left out of export unless the user includes it.
25. Plugin-host processes never open an audio device. The engine owns all output.

### When the UI dies

26. When the UI dies, held audition voices go silent within the keep-alive timeout of item 23 plus the release ramp, and the audio process keeps playing. The policy for a UI death is ADR-0002 item 3. What happens when the audio process itself dies is defined in ADR-0013 item 25.

### Memory

27. Memory is reserved through one central reservation ledger. Its budget is sized from the memory available at runtime. No fixed gigabyte limits are hard-coded.
28. A request that does not fit produces a clear message to the user.
29. Targets: an 8 GB machine runs the UTAU chain; a 16 GB machine runs the AI chain.

### File formats

30. Decoding uses Symphonia (exact 0.6.1, with an explicit feature list; ADR-0019). One decoder feeds peaks, playback and export. Encoder delay and padding (Opus pre-skip, AAC and MP3 priming) are handled explicitly, and the decoder drains every frame at end of stream. Compressed timeline sources are converted once at import into the RF64/W64 intermediate of item 34, at their own rate, with the trim recorded. Peaks, playback and export read only that intermediate.
31. Opus uses opus-rs only after it passes our interop tests (libopus test vectors and round trips against libopus). Until then the opus crate is the fallback; it binds libopus through opusic-sys, and that C build is pinned and vendored. ffmpeg is not bundled.
32. Every decode has a deadline and a cancel path. Untrusted input is parsed on a non-real-time thread with panics caught, and failures end as a coded error. A fuzz and corpus test covers WAV with SMV0 chunks, WAVE_FORMAT_EXTENSIBLE, 32 channels, ADTS, MP4-AAC, MP3, Opus and Vorbis, and checks golden hashes and exact sample counts.
33. Unsupported formats are refused with a message that carries an error code (ADR-0013).
34. We read and write RF64 and W64 (WAV over 4 GB) with our own code. Render products and the intermediate format for long files use them too.
35. Export formats are WAV, FLAC and Opus. MP3 encoding exists only as an optional component, because all MP3 encoders found are LGPL. That component keeps its LGPL obligations apart from the GPL-3.0-or-later application code (ADR-0017).

### Mixing and plugins

36. Built-in DSP comes first: EQ, compressor, limiter, reverb and loudness meter. We write the compressor ourselves.
37. The mixer has insert slots, sends and buses from the first version. Later effect sources plug into this structure without changing it.
38. The first extension points are an effect API and the script API (ADR-0006).
39. Third-party effects come in the later mixing and extensions phase: CLAP first, then VST3. They run out of process, in an optional plugin-host component (ADR-0004). Their editors open as floating windows.
40. Third-party native code never runs inside the engine process (ADR-0002, ADR-0004).
41. Instrument plugins wait for the instrument-track phase.
42. Recording and low-latency monitoring are not built now. Their interfaces are kept. Exclusive mode, low-latency shared mode and ASIO wait for them (ADR-0020).

### Engine acceptance gate

43. UI work depends on the engine only after the engine passes its acceptance tests on the release build: memory flatness (a 120-minute project peaks less than a fixed budget (64 MB as the working figure) above the same project at 10 minutes, on 44.1, 48 and 96 kHz devices), overload and Hold, playback against export (one graph), clock accuracy, the transport fuzz, zero audio bytes on IPC, and golden-hash reproducibility. Any upgrade of an engine dependency is a planned change gated by these tests, and a failure blocks the release.

## Consequences

Easier:

- What the user hears in playback is what export writes. v1's two mixers and v2's browser engine are both gone.
- No browser sits in the audio path. A WebView update cannot break playback or export, and the lint rules keep browser audio APIs out of the UI.
- The engine can be tested headless: offline render, realtime render and export can be compared in Rust without a window.
- Silence always has a visible reason. Hold, failed phrases and device and session events are shown. The invariant of item 15 checks engine output in test builds, and ADR-0020 items 17 and 18 cover silence added after the engine.
- One clock drives the playhead, the meters and the metronome, so the UI cannot drift from what is audible.
- The device rate no longer changes the project output or the memory of decoded stems.
- A macOS port needs a CoreAudio backend behind the same device layer; ADR-0020 states its contract.
- A crashing third-party plugin cannot stop the engine, because it runs in another process. A crashing UI does not stop playback.

Harder:

- We own a DAW core: graph scheduling, disk streaming, RF64 and W64 I/O, a compressor, the transport state machine and the clock. That is more code than adopting a library would be.
- Every audio feature the UI shows, such as waveforms, level meters, audition and the metronome, needs a path through the engine. The UI cannot take a browser shortcut.
- The live bus is a second real-time path in the callback, with its own voice limit and its own tests.
- Compressed sources cost a conversion at import and disk space for the intermediate.
- Version pinning of young crates (rubato, opus-rs) needs active upkeep (ADR-0019), and each upgrade runs the acceptance gate.
- Out-of-process plugins cost context switches per block. Small buffers with many isolated instances may glitch.
- Users will bring files that Symphonia and opus-rs cannot read, such as HE-AAC or WavPack. They get a coded refusal, not a conversion.
- The MP3 component must keep a clean LGPL boundary.

Risks and how we watch them:

- Young crates at the centre (opus-rs, plugin-hosting libraries). Each needs our own interop tests before we rely on it; until opus-rs passes them, the opus crate is used.
- API churn in rubato (four major releases in 2026) and in the decoding crates. Exact pins (ADR-0019) and the acceptance gate (item 43) limit the blast radius. Churn in the device-layer crate: ADR-0020.
- Reproducibility. Golden outputs (decode, resample and render corpus) are keyed to the commit and checked on fixed CI runners. rubato and other crates pick SIMD paths at run time (AVX, SSE3, Neon). Cross-machine checks therefore use a null test with the residual at or below -120 dBFS, unless the render path pins one SIMD level. A dependency bump that changes any golden hash fails CI unless the golden files change in the same commit.
- Real-time safety on Windows. RealtimeSanitizer does not run on Windows, so the assert_no_alloc CI run with a Trace-level logger, the real-time lint and code review of the callback carry the load there.
- Overload. Hold must show as a visible pause with a reason, never as silence. The invariant of item 15 and a deliberately overloaded machine profile test it.
- Instrument sampler. If v2's SoundFont sampler is reused in the instrument-track phase: oxisynth 0.1.0 is LGPL-2.1 and has had a single release (2025-05-25). It forced an LGPL release gate in v2 (no release until the NOTICE and the licence text ship), had a verified modulation bug and no voice-count API, and panicked on bad files. It must run under the decode rules of items 30 and 32, and its behaviour is checked by oracle tests against measured output, not against the specification.

## Alternatives considered

- Browser audio (v2). Memory multiplied across processes, could not be accounted for, and regressed with WebView2 updates. The runtime updated itself, so its version could not be pinned.
- Browser audio APIs in the UI for small tasks such as audition, meters or waveform decoding. That would bring back a dependency we cannot pin, so the lint rules forbid it.
- Separate mixers for playback and export (v1, and v2's export path). Export differed from what the user heard.
- Adopting an existing Rust engine (Firewheel, Kira, rodio, the archived Meadowlark engine). None is a DAW core with offline render and disk streaming. We borrow ideas instead: Firewheel's compiled schedule and SoundCraft's shared realtime and offline engine.
- Bundling ffmpeg. It is a large external dependency, and the project aims to avoid those. Symphonia and opus-rs cover the common formats.
- Playing on in silence over audio that is not ready, as OpenUtau does in loop playback. In v2 the owner rejected the variant that went silent, so Hold applies in loop playback too.
- Following the device sample rate (v2). The engine rate then changed per machine: a 96 kHz device doubled the memory of decoded stems, and a Remote Desktop session ran at 44.1 kHz. A resampler we did not choose set the quality, and Windows documents no quality figure for its sample-rate converter (ADR-0020).
- Auditions through the normal render-ahead ring. The real-time rules stay simpler, but first sound would wait behind the ring's fill-ahead; the 30 ms target needs the live bus.
- Hosting third-party plugins in the engine process. v1 ran plugin rendering in process; any native fault there, such as the recorded segfault in its plugin library, took the whole backend down.
- Third-party plugins from day one. The owner chose built-in effects plus APIs first and moved plugin hosting to the later mixing and extensions phase.
- Fixed memory caps per machine class. The owner wants defaults that adapt to the machine, not one cut for low-end hardware.

## Open questions

- The default sample rate for new projects.
- The memory-flatness budget of the acceptance gate: 64 MB is a working figure, to be confirmed by the prototype measurements.
- Which process owns the memory ledger (core or audio), and what it covers beyond audio buffers, for example ML working sets and undo history.
- Whether an optional, user-installed decoder component may cover formats Symphonia cannot read.
- Disk streaming: adopt a library (creek has had no release since 2025-09 and lacks AAC/MP4 support) or write our own.
- Plugin hosting details for the later mixing and extensions phase: timeout behaviour, and storing plugin state as versioned blobs with a reload check on save. Process grouping is open in ADR-0002.
- Inserts, sends and buses are in the first version by owner decision. When the full built-in effect set, the mixer UI and the script API (ADR-0006) ship, in the first version or in the later mixing and extensions phase, is not settled.
- The FLAC export encoder needs a decision after its check: flacenc (pinned in ADR-0019) is the candidate, and the check decodes its output with Symphonia and requires it to return the input samples exactly.
- Whether a muted video preview slaved to the engine clock is ever allowed in one window. If so, ADR-0015 item 12 gets a one-window `media-src` exception through a new decision; `docs/dev/ui-audio-lint.md` reserves an exempted video module for that case.
- Where timeline sources and render products at a rate other than the project rate are converted to the project rate: when they are imported or cached, or when the engine reads them. The one-rate rule for sample frames is ADR-0007 item 17. For compressed sources, item 30 keeps the intermediate at the source's own rate and has peaks, playback and export read only that intermediate, so converting them at import or into a cache would change item 30.
- The interval and timeout of the audition keep-alive (item 23), and the length of the release ramp that follows a missed keep-alive (item 26; 50 ms is the working figure), to be set from the prototype measurements.
- How golden outputs are keyed. The reproducibility risk above keys them to the commit, but tracked tooling and configuration files never store commit hashes of this repository (ADR-0018 item 9).
- What "the release build" of item 43 means: a build with Cargo's release profile, or the release pipeline, which runs with network access denied (ADR-0019 item 9) and with source path prefixes remapped (ADR-0018 item 25). The prototype phase runs the acceptance tests on both.
