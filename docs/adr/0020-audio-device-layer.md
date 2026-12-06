# ADR-0020: Audio device layer

- Status: Accepted
- Date: 2026-12-06

## Context

The audio engine (ADR-0008) runs in its own `audio` process (ADR-0002) and reaches the operating system's audio API only through a device layer of its own. This ADR decides that layer: the backend on Windows, how output streams are opened, how device and session events are handled, what is logged, and what a macOS port must provide. The engine itself (render function, Hold, clock, sample rate, voices) is in ADR-0008.

The device layer is where the system audio stack, drivers, other applications and the user's system settings act on our output without our control. The owner's principle applies directly: never depend on anything that updates itself and cannot be pinned. Under it, layers we do not control are probed and logged, so that a problem can be diagnosed and is never silent (ADR-0019). The choices below were made on research evidence and reported to the owner, who may supersede them with a new ADR.

Lessons from UtaiSynthesizer (v2):

- v2 had no native audio output, no device selection and no device-change handling. Playback ran at whatever rate the device used (ADR-0008).

Why WASAPI directly, and why not cpal on Windows:

The earlier research direction wrapped cpal behind a thin trait and planned the wasapi crate only for Windows low-latency shared mode later. Checking the device requirements in this ADR against cpal's source and changelog showed that cpal cannot meet them on Windows. The requirements need direct access to WASAPI: session events, the stream category, padding and clock probes, and a fixed COM apartment.

Facts about cpal (as of 2026-12):

- cpal 0.18.2 (2026-08-16, Apache-2.0) covers WASAPI shared mode, CoreAudio and optional ASIO.
- Its WASAPI output always sets AUTOCONVERTPCM and SRC_DEFAULT_QUALITY. It never calls SetClientProperties, so its streams are not tagged with the Media category; the base category is Other.
- It registers no IAudioSessionEvents, so it cannot report why a session was disconnected.
- Its callback exposes neither the buffer padding nor the device clock, so starvation and clock-discontinuity probes are impossible through it.
- It initialises COM as a single-threaded apartment (STA) by default, waits on the stream event with an INFINITE timeout, and ends its stream thread on any error.
- Its default output stream uses automatic stream routing. For such a client the wasapi crate's documentation notes that Microsoft does not say which device role the stream follows, or what a running stream sees when it is moved to a device with another mix format. No device object stands behind such a client, so the endpoint cannot be logged from it.
- 0.18.2 ships known WASAPI defects: undefined render-buffer content at stream start, and a leaked MMCSS registration when its realtime feature is on. Its changelog lists a further defect: a pause right after start plays silence on resume.
- Issue #1402 (https://github.com/RustAudio/cpal/issues/1402): after a device is removed, disabled or enabled, opening the default device fails until the process restarts. cpal's notification callbacks initialise STA COM on pool threads, which fails when another thread of the process uses the multithreaded apartment (MTA). The issue is open, and the defect is still present on the master branch as of 2026-12-05.
- The master branch's unreleased changes are breaking: play is renamed to start, and the xrun error kind added in 0.18.2 is replaced by a callback field.
- With its asio feature on and no SDK path set, cpal's asio-sys build downloads the ASIO SDK from an unpinned redirect into the system temporary directory and checks no hash.

Facts about the wasapi crate:

- wasapi 0.28.0 (2026-11-28, MIT, MSRV 1.85) exposes DisconnectReason, session and device event callbacks, StreamCategory, AudioClock, IAudioClient3, the ducking preference and the session display name.
- It had breaking minor releases roughly monthly in late 2026 (0.25 to 0.28 between 2026-10-01 and 2026-11-28).
- It logs through the log crate (trace!) in its per-period render calls.
- Exclusive mode does not work on its automatically routed default-device client.

Facts about Windows audio (Microsoft documentation):

- Microsoft gives no quality figure for its shared-mode sample-rate converter.
- IAudioClient3::InitializeSharedAudioStream accepts only the EVENTCALLBACK flag, so automatic format conversion is unavailable there, and it does not let the caller choose a buffer size. A small IAudioClient3 period is imposed on every application on the endpoint, and opening one can fail with ENGINE_PERIODICITY_LOCKED or ENGINE_FORMAT_LOCKED.
- Exclusive mode silences every other application on the endpoint. Microsoft asks for a user-visible fallback to shared mode and prompt release of the device.
- Since Windows 7 the default communication device can differ from the default device, so one default switch can fire one to three IMMNotificationClient callbacks. These callbacks must not block, must not register or unregister, and must not release the final MMDevice reference.
- A session disconnect carries one of six reasons: DeviceRemoval, ServerShutdown, FormatChanged, SessionLogoff, SessionDisconnected and ExclusiveModeOverride.
- WASAPI gives no underrun signal for render streams.
- Microsoft's exclusive-mode render sample bounds its event wait at 2000 ms, joins the MMCSS task 'Pro Audio' and reverts it when the stream stops.
- On Modern Standby, Windows suspends desktop applications in a phase that starts only when no audio playback is occurring. From Windows 11 24H2, audio playback is not supported when standby is entered explicitly (power button, lid or Start); it continues only when the system idles to screen off. A windowless process can subscribe to suspend and resume notifications directly.
- Windows quality of service treats processes that play audio as high priority. Its visibility rule covers processes that own a window or descend from one. During export the windowless audio process is neither audible nor visible, so it falls to other rules (inferred).
- Silence can come from outside the application with no error: communications ducking during a call, a Volume Mixer mute that persists across restarts by default, and per-application output device preferences (Windows 10 and later). Without a session display name, these settings are expected to attach to the name of the audio process's executable (inferred; a drill checks it).
- On Windows 10, a Bluetooth Classic headset exposes separate Stereo and Hands-Free endpoints; while the headset is in hands-free mode, audio sent to the Stereo endpoint is discarded. Windows 11 unifies the endpoints, switches to hands-free when a microphone opens or a Communications-category output plays, and resamples automatically.

Facts about ASIO and thread-priority helpers:

- The ASIO SDK 2.3.4 (2025-10-15) is licensed as proprietary or as GPLv3 without 'or later'. The SDK zip also holds BSD-licensed host-side helper files and Microsoft files marked 'All Rights Reserved' with no grant, and cpal's asio-sys compiles those files. ASIO drivers are third-party native code that load into the process that opens them.
- audio_thread_priority joins the MMCSS task 'Audio', not 'Pro Audio', and calls info! and format! on the audio thread when it promotes and demotes a thread.

Facts for a macOS port (cpal source and Apple documentation):

- cpal's master branch (2026-12-05) gives macOS 14.2 as its CoreAudio minimum and has listeners for DeviceIsAlive, NominalSampleRate, default-output changes and ProcessorOverload. The overload listener fires on the real-time thread.
- cpal does not handle hog mode, the macOS exclusive use of a device.
- Only real-time threads can join an audio workgroup. AudioWorkIntervalCreate needs macOS 11 or later.

## Decision

### Backend

1. The engine reaches devices only through our own device trait. No engine code outside the device layer calls a backend crate directly, and a CI dependency check enforces this (`docs/dev/ui-audio-lint.md` rule 13).
2. On Windows the backend is WASAPI through the wasapi crate, pinned to exactly 0.28.0 (MIT) under the rules of ADR-0019. cpal is not used on Windows.
3. cpal is the candidate backend for the macOS port. It is pinned to an exact release when that port starts, and its asio feature is never enabled.

### Stream format and mode

4. Windows output uses shared mode and is event driven. It opens at the endpoint mix format (rate and channel layout from GetMixFormat), sets stream category Media through SetClientProperties (never Communications) and stays non-RAW. AUTOCONVERTPCM is not set. If a fallback ever opens at another format, it sets AUTOCONVERTPCM together with SRC_DEFAULT_QUALITY and logs that it did. The engine maps its channels to multichannel mix formats (HDMI, 5.1) itself, and its own resampler converts from the project rate to the mix-format rate (ADR-0008, Sample rate).
5. Exclusive mode and IAudioClient3 low-latency shared mode stay off until recording or monitoring is in scope (ADR-0008).
6. ASIO is not offered before recording exists. If it is ever offered, all of the following apply:
   - It is a separate, GPLv3-only build under the licence rules of ADR-0017 item 10; the regular build of the GPL-3.0-or-later application code contains no ASIO.
   - The SDK zip is vendored and checked against SHA-256 d5ebf0c20dd2c5f43771fd0c1418f4b361bf52434ee670097cfa6b3a335e2eca (8,910,208 bytes). Only an allow-list of SDK files is compiled, and the build has no network access (ADR-0019).
   - ASIO drivers load in a separate device-host process, never in the audio process (ADR-0002 would add that process to its table).
   - The legal review of ADR-0017 (item 10) covers the ASIO build and its file allow-list.

### Threads and COM

7. The device thread joins the MMCSS task 'Pro Audio', or 'Audio' if 'Pro Audio' does not exist, through direct calls to AvSetMmThreadCharacteristicsW. It calls AvRevertMmThreadCharacteristics before it exits. A refusal is reported as a visible, logged degradation. audio_thread_priority is not used.
8. Render and IO threads are opted out of power throttling (EcoQoS) while playing or exporting. Correct timing never depends on timeBeginPeriod.
9. All WASAPI objects are created and released on one engine control thread. Every engine thread that uses them (control, device, clock publisher) joins the MTA. The engine never initialises STA on a thread it does not own. IMMNotificationClient and IAudioSessionEvents callbacks only set flags or push into a preallocated queue. They never register or unregister, wait, or release the final MMDevice reference.

### Routing

10. The output picker offers 'System default' (preselected) plus specific endpoints, which are stored by endpoint ID. Routing is manual. The engine resolves GetDefaultAudioEndpoint(eRender, eConsole), follows only eConsole changes from IMMNotificationClient, and ignores eMultimedia and eCommunications. Automatic stream routing (DEVINTERFACE_AUDIO_RENDER) is not used. In 'System default' mode, a change of the default device causes exactly one stream rebuild and a notice that names the new device. When a specific device is chosen, playback never moves to another device without telling the user.

### Device events and recovery

11. Every disconnect is classified. The engine registers IAudioSessionEvents::OnSessionDisconnected for the six reasons. When only an HRESULT arrives, it classifies afterwards: an endpoint that is missing or not ACTIVE means removal, DEVICE_IN_USE on reopen means an exclusive takeover, a changed mix format means a format change, and SERVICE_NOT_RUNNING means the audio service stopped. The reason becomes an error code (ADR-0013) that is shown within 1 s and logged.
12. Recovery. The control thread, never the device thread, releases the dead client and all its services. It reopens the current default ('System default' mode) or the same endpoint ID (specific mode) at the new mix format and maps the playhead to the same project frame. Retries back off from 100 ms for up to 10 s in total; after that the transport holds with the reason and a Retry action. Losing a specific device holds the transport within 500 ms and offers 'Use system default'. A successful reopen continues playback after a format change and after a move to the new default in 'System default' mode. After the loss of a specific device, an exclusive takeover or sleep, the transport stays held and item 13 applies. Which group an audio-service restart and the other remaining cases belong to is open (Open questions).
13. No automatic resume. After a device returns, another application releases exclusive mode, or the computer wakes, playback stays paused at the held position until the user presses Play, and Play resumes from the held frame. Unlike the engine's Hold for audio that is not ready (ADR-0008), these holds never end by themselves.
14. When another application takes exclusive mode, the transport holds at the last audible frame, shows the reason, and retries once per second without busy-waiting.
15. Suspend and resume. The windowless audio process subscribes with RegisterSuspendResumeNotification(DEVICE_NOTIFY_CALLBACK). On suspend it holds, stops the stream and records the position. On resume it rebuilds with backoff for up to 10 s without blocking the UI, then stays paused with a message.
16. Stall watchdog. A non-real-time supervisor thread checks a heartbeat counter every 50 ms; each device callback advances the counter. If the transport is Playing and the counter has not moved for max(4 x device period, 200 ms), the supervisor logs 'device stalled', tears the stream down and recovers through item 12.

### Silence from outside the engine

17. Silence from outside the engine must be visible. The engine opts out of communications ducking (IAudioSessionControl2::SetDuckingPreference) or detects ducking. The opt-out is set before the first stream start, because it takes effect only after a stop and start. It gives the session a display name and icon, watches session volume and mute (OnSimpleVolumeChanged), and shows session mute, volume 0 or a per-application device redirect as the reason for silence.
18. Bluetooth. No capture endpoint is opened while recording is off, and the Communications category is never used. Bluetooth endpoints are detected; the picker shows a latency and hands-free hint, and a user output-latency offset is available (the clock adds it; ADR-0008). Where hands-free mode can be detected (separate Stereo and Hands-Free endpoints on Windows 10), playback holds with 'headset switched to hands-free' instead of playing into discarded output.

### Logging

19. Each stream open is logged with: endpoint ID, friendly name, form factor, Bluetooth flag, driver provider and version, mix format, stream format, stream flags, default and minimum period, GetStreamLatency, MMCSS task and result, RAW support, active effects or spatial-sound state where they can be queried, backend crate and version, and the Windows build. A probe that fails is logged as 'unknown (HRESULT 0x...)'; it is never omitted. This applies the rule for probing layers we do not control (ADR-0019), so that a fault after a system or driver update can be tied to that update.

### macOS port contract

20. The macOS backend keeps the same engine contract. With cpal, the candidate of item 3, it uses cpal's CoreAudio listeners. A device that is no longer alive is handled as removal. A change of the device's nominal sample rate rebuilds the stream at the new rate. A default-output change is followed in 'System default' mode. A processor-overload report only increments a counter, because it arrives on the real-time path.
21. Real-time threads we create join an audio workgroup: the device workgroup when they run in sync with I/O, otherwise a workgroup from AudioWorkIntervalCreate (macOS 11 or later). Non-real-time render threads do not join.

## Consequences

Easier:

- Every disconnect has a named reason, and every stream open leaves a full log line, so device problems can be diagnosed instead of passing silently.
- Output is tagged as Media, opens at the mix format, and in the normal path does not pass through the Windows sample-rate converter, whose quality Microsoft does not state.
- Manual routing gives one rebuild per default change and an endpoint that can always be logged.
- Silence caused by ducking, session mute, volume 0, a redirect or a hands-free switch shows a reason. The engine's silence invariant checks only engine output (ADR-0008), so these checks cover the silence added after the engine.
- The device trait keeps the backend replaceable: cpal for macOS, or a COM layer of our own, fits behind it.

Harder:

- We own the Windows device policy: routing, recovery, suspend and resume, the watchdog, COM rules and session events. That is more code than a cross-platform crate would need.
- The engine maps channels for multichannel mix formats itself, work that the Windows format conversion would otherwise do.
- Manual routing gives up the seamless moves of automatic stream routing; each default change costs a rebuild.
- The wasapi crate releases breaking minor versions about monthly. Each upgrade is a planned change gated by the engine acceptance tests (ADR-0008).
- There is no exclusive mode, no low-latency shared mode and no ASIO until recording or monitoring is in scope.
- A macOS port needs a second backend, and its device contract still has gaps (Open questions).

Risks and how we watch them:

- The system audio stack and device drivers change outside our control. The per-open log records their versions so that a regression can be tied to an update.
- The wasapi crate's per-period trace! calls run on the device thread. The static log level and the assert_no_alloc CI run with a Trace-level logger (ADR-0008) catch a regression.
- The evidence that some drivers fail to recover after sleep is weak. A driver that fails to recover is logged with its driver version and shown with a Retry action.
- Whether Windows 10 hands-free mode can always be detected is unverified. Where it cannot, the log records the case as undetectable, and the picker's Bluetooth hint stays visible.
- Whether spatial sound virtualises a plain stereo WASAPI stream is undocumented. The per-open log records the spatial-sound state where it can be queried.
- How per-application device preferences interact with GetDefaultAudioEndpoint is unverified. The silence-reason checks of item 17 must cover it.

## Alternatives considered

- cpal on Windows. Not chosen: it cannot meet the requirements above (forced AUTOCONVERTPCM, no stream category, no disconnect reasons, no padding or clock probes, STA COM, an INFINITE wait, thread end on any error), and issue #1402 is still open.
- A reviewed cpal master revision. Not chosen: it still has the #1402 defect and carries unreleased breaking changes.
- cpal for streams plus the wasapi crate as an MTA side channel. Not chosen: #1402 fails when another thread of the process uses the MTA and a device is removed, disabled or enabled, so this design would likely trigger it.
- A thin COM layer of our own. Not chosen now: the wasapi crate already exposes the needed interfaces under MIT. The device trait keeps this option open.
- Automatic stream routing. Not chosen: the followed role and the behaviour on a format change are undocumented, there is no device to log, and exclusive mode fails on such a client.
- Exclusive mode or IAudioClient3 now. Not chosen: exclusive mode silences every other application on the endpoint, and a small IAudioClient3 period is imposed on every application on the same endpoint. Neither is needed before recording or monitoring.
- ASIO now. Not chosen: there is no recording yet, an ASIO binary is GPLv3-only, the SDK zip mixes licences, the drivers are third-party native code and would need a separate device-host process (item 6, ADR-0002), and the stock build path downloads the SDK without a hash.
- audio_thread_priority for MMCSS. Not chosen: it joins 'Audio' rather than 'Pro Audio' and logs and formats on the audio thread.

## Open questions

- After an audio-service restart (ServerShutdown, or SERVICE_NOT_RUNNING on reopen), a remote-session logoff or disconnect (SessionLogoff, SessionDisconnected) or a rebuild by the stall watchdog (item 16): whether a successful reopen continues playback, as after a format change, or the transport stays held under item 13.
- The minimum macOS version for the port; with cpal as the backend it is at least 14.2.
- macOS hog mode: cpal does not handle it. The resulting error and stream behaviour are unverified and need a drill.
- macOS Bluetooth and AirPods behaviour has not been researched.
- When recording or monitoring comes into scope: whether exclusive mode, IAudioClient3 or ASIO is then offered, under the conditions of items 5 and 6.
