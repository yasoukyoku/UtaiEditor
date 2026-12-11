# UI audio and media lint rules

This document lists the checks that keep sound and media out of the UI. It implements two decisions:

- ADR-0008: the UI makes no sound. All audio (playback, export, preview, audition, metronome, level meters and waveform data) is native and runs in the audio process.
- ADR-0023 item 3, which replaces ADR-0016 item 14: CI rejects browser audio, media and speech APIs in UI code, from the first commit. ADR-0023 owns the UI lint list; this document holds the detailed audio and media rules.

Lint cannot see everything: dynamic property access, component-contributed web UI (if it is ever allowed; open in ADR-0004, see ADR-0015 item 13), and sounds that the shell itself makes. Two runtime layers back the static rules. The tripwire module in every window and worker reports access to a forbidden API (rule 11). The shell's guard forces every webview muted and watches its audio state (rule 12, decided in ADR-0015 item 12). Both report through error codes. `UI_AUDIO_EMITTED`, for audio from a UI webview, is ADR-0013 item 4b. `UI_AUDIO_API_ACCESS`, for access to a forbidden API, is defined by rule 11 here and enters the ADR-0013 error-code table like every code (ADR-0013 item 14). The UI-silence gate of the shell bake-off (ADR-0015) checks the whole chain end to end.

The document also lists related checks that use the same tooling: the audio clock source in UI code (rule 3), the self-updater ban (rule 7, ADR-0019), the crate boundary that keeps device crates inside the audio engine and decode crates inside the audio engine and the `utau` worker (rule 13), lock file hygiene (rule 14, ADR-0019), and three UI rules of ADR-0015: no same-heap pop-outs (rule 15), no browser storage (rule 16) and IME-safe Enter (rule 17).

## Terms

- UI code: all TS and TSX of the frontend (`ui/`), including window code, Worker and SharedWorker sources, docked panels and component UI contributions built in this repository, plus the TS of the shell's preload and main process (`shell/`).
- Shell main process: the Tauri Rust process or the Electron main process.
- Exempted video module: if video preview is ever enabled, one module may render exactly one muted `<video>` that is slaved to the engine clock. No other module is exempt. Enabling it also needs a `media-src` exception for that one window, which needs a new decision (open in ADR-0008). Until such a decision exists, no module is exempt, and `media-src 'none'` applies to every window.
- ClockReader: the UI module that reads the engine's clock record (ADR-0003, ADR-0008). ClockSlave: the part of the exempted video module that follows that clock.

## Rules

### 1. Browser audio and media globals

- Pattern: ESLint `no-restricted-globals` with `{checkGlobalObject: true}`. Names: `AudioContext`, `webkitAudioContext`, `OfflineAudioContext`, `webkitOfflineAudioContext`, `BaseAudioContext`, `AudioWorklet`, `AudioWorkletNode`, `AudioWorkletProcessor`, `registerProcessor`, `AudioBuffer`, `AudioBufferSourceNode`, `AudioScheduledSourceNode`, `OscillatorNode`, `GainNode`, `AnalyserNode`, `BiquadFilterNode`, `IIRFilterNode`, `StereoPannerNode`, `PannerNode`, `ConvolverNode`, `DelayNode`, `DynamicsCompressorNode`, `WaveShaperNode`, `ConstantSourceNode`, `ChannelMergerNode`, `ChannelSplitterNode`, `PeriodicWave`, `MediaElementAudioSourceNode`, `MediaStreamAudioSourceNode`, `MediaStreamAudioDestinationNode`, `Audio`, `HTMLAudioElement`, `HTMLMediaElement`, `HTMLVideoElement`, `MediaSource`, `ManagedMediaSource`, `SourceBuffer`, `MediaRecorder`, `MediaStream`, `MediaStreamTrack`, `MediaStreamTrackProcessor`, `MediaStreamTrackGenerator`, `AudioDecoder`, `AudioEncoder`, `AudioData`, `EncodedAudioChunk`, `VideoDecoder`, `VideoEncoder`, `VideoFrame`, `EncodedVideoChunk`, `speechSynthesis`, `SpeechSynthesisUtterance`, `SpeechRecognition`, `webkitSpeechRecognition`, `RTCPeerConnection`.
- Scope: all UI code, including Worker and SharedWorker sources. The one exception: `HTMLMediaElement` and `HTMLVideoElement` inside the exempted video module.
- Why: ADR-0008 forbids browser audio and media decoding in the UI. v2 built its transport, preview and export on these APIs. With `checkGlobalObject` the rule also catches access through `window.`, `self.` and `globalThis.` (https://eslint.org/docs/latest/rules/no-restricted-globals). WebCodecs is also exposed in dedicated workers (not checked against a primary source), so worker sources are in scope.

### 2. Media creation and use through members and factories

- Pattern: ESLint `no-restricted-syntax` with these selectors:
  - `NewExpression[callee.name='Audio']`
  - `CallExpression[callee.property.name=/^createElement(NS)?$/][arguments.0.value=/^(audio|video|source|track|object|embed|bgsound)$/i]`
  - `CallExpression[callee.name='createElement'][arguments.0.value=/^(audio|video|source|track|object|embed|bgsound)$/i]`, for a `createElement` imported under its own name, as from React; an import renamed with `as` is not caught
  - `CallExpression[callee.property.name='createElementNS'][arguments.1.value=/^(audio|video|source|track|object|embed|bgsound)$/i]`, because `createElementNS` takes the tag as its second argument
  - `MemberExpression[property.name=/^(decodeAudioData|createMediaElementSource|createMediaStreamSource|createMediaStreamDestination|createOscillator|createBufferSource|createBuffer|createGain|createAnalyser|audioWorklet|setSinkId|sinkId|captureStream|getUserMedia|getDisplayMedia|enumerateDevices|selectAudioOutput|baseLatency|outputLatency|getOutputTimestamp)$/]`
  - `MemberExpression[object.name='navigator'][property.name=/^(mediaDevices|mediaSession|audioSession)$/]`
  - the same member names in computed form, such as `ctx['decodeAudioData']` and `navigator['mediaDevices']`
  - every selector above that tests a string also matches a template literal without substitutions, such as `` document.createElement(`audio`) ``
- Scope: all UI code, including workers and the shell's preload and main TS. Our own APIs must not reuse these member names.
- Why: these selectors catch creation and use that bypass the constructor ban: `document.createElement('audio')`, `decodeAudioData` on any object, and output-device switching. v2 decoded whole audio files in the page and read the audio context's time for the playhead.

### 3. Audio time comes only from the clock record

- Pattern: in modules under `ui/**/{transport,playhead,timeline,audition,meter}/**`, `no-restricted-syntax` bans `MemberExpression[object.name='performance'][property.name='now']`, `MemberExpression[object.name='Date'][property.name='now']` and `MemberExpression[property.name=/^(currentTime|playbackRate)$/]`. The ClockReader module is exempt. The ClockSlave of the exempted video module is exempt for `currentTime` and `playbackRate`.
- Scope: UI modules that draw the playhead, meters or audition state.
- Why: the engine's clock record is the only time source for audio (ADR-0008). v2's pitch-curve preview retuned a tone once per frame from `performance.now`, and v1 checked loop ends inside the animation-frame callback. In v2 the UI ran its own clock beside the audio clock, which caused playhead drift and jumps.

### 4. Media elements in JSX

- Pattern: ESLint `no-restricted-syntax` with the selector `JSXOpeningElement[name.name=/^(audio|video|source|track|object|embed|bgsound)$/]`. It replaces eslint-plugin-react's `react/forbid-elements`, which does not install with ESLint 10 (eslint-plugin-react 7.37.5; ADR-0023). Calls of `createElement` with these tags, as a member such as `React.createElement` or imported under its own name, are caught by rule 2.
- Scope: all UI TSX. The exempted video module may render exactly one muted, clock-slaved `<video>`.
- Why: v1 played sound through `<audio>` elements in nine workflow nodes and in a training batch node. Together with rule 2, the rule checks JSX elements and `createElement` calls.

### 5. Media tags in string content

- Pattern: ESLint `no-restricted-syntax` on string content: `Literal[value=/<\\s*(audio|video|source|track|object|embed|bgsound)\\b/i]` and `TemplateElement[value.raw=/<\\s*(audio|video|source|track|object|embed|bgsound)\\b/i]`.
- Scope: all UI TS and TSX, and the shell TS.
- Why: stops media tags being injected through `innerHTML`, `insertAdjacentHTML` or Markdown and HTML renderers, which the JSX rule cannot see.

### 6. Audio libraries and direct file access

- Pattern: ESLint `no-restricted-imports` (paths and patterns): `wavesurfer.js`, `howler`, `tone`, `standardized-audio-context`, `pizzicato`, `soundtouchjs`, `peaks.js`, `waveform-data`, `audiobuffer-to-wav`, `web-audio-*`, `node-web-audio-api`, `speaker`, `naudiodon`, `play-sound`, `sound-play`, `audic`, `react-player`, `video.js`, `hls.js`, `dashjs`, `@ffmpeg/*`, `ffmpeg.wasm`. Also `@tauri-apps/plugin-fs`, `node:fs` and `fs` everywhere in UI code except one allow-listed settings import and export module. Dynamic `import()` and `require()` of the same modules, named by a string or a template literal without substitutions, are banned by `no-restricted-syntax`, because `no-restricted-imports` sees only static imports and re-exports. The same list runs as a CI denylist over the UI and shell `package.json` and `package-lock.json`, so transitive installs also fail.
- Scope: UI code, the shell TS, and the UI and shell `package.json` and `package-lock.json` files.
- Why: v1 used the Web Audio backend of a waveform library. v2 read whole audio files into the page through the Tauri file-system plugin. The UI never holds audio bytes (ADR-0003).

### 7. Self-update ban

- Pattern: cargo-deny `[bans] deny = [{crate='tauri-plugin-updater'}]`. The npm denylist adds `electron-updater`, `update-electron-app` and `@tauri-apps/plugin-updater`. `no-restricted-syntax` bans `MemberExpression[object.name='autoUpdater']`, `ImportSpecifier[imported.name='autoUpdater']` and `ObjectPattern > Property[key.name='autoUpdater']` (taking it by destructuring).
- Scope: the Rust workspace, the UI and shell packages, and the Electron main TS.
- Why: nothing updates itself (ADR-0019); updates go through the guardian (ADR-0018). v2 shipped the Tauri updater plugin.

### 8. A silent shell

- Pattern: for Electron main and preload TS, `no-restricted-syntax` bans `MemberExpression[property.name='beep']` and `setAudioMuted` calls whose first argument is anything other than the literal `true` (`CallExpression[callee.property.name='setAudioMuted']:not([arguments.0.value=true])`), because the webview is never unmuted and a variable argument cannot be checked. `no-restricted-imports` bans `child_process` and `node:child_process` in all shell TS, with no exception, and `no-restricted-syntax` bans their dynamic `import()` and `require()`. A custom rule requires every `new Notification(...)` to pass an object literal whose last `silent` property is the literal `true`, with no spread, and no computed key that is not a literal, after it, because a later property overrides an earlier one; this covers Electron's notification and the web Notification API. It finds the constructor as the global, a member named `Notification` (`window.Notification`, `electron.Notification`), an import of that name under any local name, a destructured property of that name, or a `const` that holds one of these; a class or function of the file with that name is not it. A constructor passed through a parameter or a longer chain of names, or called through `Reflect.construct`, is out of its reach. For Tauri, a custom rule rejects a `sound` property in the options of `sendNotification` (found the same way, namespace imports included), and an options argument that it cannot read (a variable, or an object with a spread or a computed key that is not a literal).
- Scope: Electron main and preload TS; the two notification rules also apply to all UI code, where the web Notification API and the Tauri notification plugin are called.
- Why: keeps the shell itself silent: no OS beep, no notification sound, no spawned player, and the webview is never unmuted (ADR-0015 item 12). Apart from the web runtime's own processes (the ui row of ADR-0002 item 2), no ADR gives the shell a process to start; the guardian starts the UI (ADR-0002 item 3, ADR-0015 item 8).

### 9. HTML and Content Security Policy

- Pattern: html-eslint (v0.69.0) `no-restricted-tags` for `audio`, `video`, `source`, `track`, `object`, `embed` and `bgsound` (and for the frames of rule 11), `no-restricted-attrs` for `autoplay`, `muted` (outside the exempted video template) and `controls` on media (and for the declarative shadow roots of rule 11, `shadowrootmode` and `shadowroot`), and `no-duplicate-attrs`, because browsers use the first of repeated attributes, as the CI checks of this rule and rule 11 do. A CI test also checks that every window's `index.html` carries a Content-Security-Policy meta with `media-src 'none'`, `script-src 'self'` (no `blob:`, no `data:`), `worker-src 'self'`, `frame-src 'none'` and `default-src 'self'`. The same test fails when any directive, `img-src`, `font-src`, `style-src` and `connect-src` included, lists a wildcard, an `http:` or `https:` scheme source, or a remote host; `connect-src` may list only `'self'`, the shell IPC endpoint and the tile scheme of ADR-0003 item 7a, and `img-src` may add only that tile scheme (ADR-0015 item 13). The policy may hold only the directives `default-src`, `script-src`, `style-src`, `img-src`, `font-src`, `connect-src`, `media-src`, `worker-src`, `frame-src`, `object-src`, `base-uri` and `form-action`; any other, such as `script-src-elem` or `trusted-types`, fails. Directives are split at ASCII whitespace only, as browsers split them. The meta must be a direct child of an explicit `<head>`, outside `noscript` and `template`, and come before any script, style sheet or link, and before anything that ends the head in the HTML parser (an element that does not belong in the head, such as `<p>` or `<img>`, or text other than white space); browsers ignore it after that. A page that holds what the test's parser cannot read as browsers do (a meta, link, style or script tag in svg or math content or in a comment, a CDATA section, a processing instruction) fails.
- Scope: all UI HTML: window entry pages, templates and bundled help pages.
- Why: `media-src 'none'` blocks loading in `<audio>` and `<video>` (https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy/media-src). Without `blob:` in `script-src`, a blob-URL AudioWorklet, which v2's audio calibration kit used, cannot load. CSP does not cover Web Audio, so it backs the JS rules and does not replace them. `default-src 'self'` and the ban on remote sources implement the local-content lock of ADR-0015 item 13; the exact policy string is fixed in the shell prototype.

### 10. Media files in styles and the bundle

- Pattern: Stylelint `declaration-property-value-disallowed-list` with `{'/.*/': ['/url\\([^)]*\\.(wav|mp3|ogg|oga|opus|flac|m4a|aac|weba|webm|mp4|m4v|mov|mkv|avi)\\b/i']}`, plus a check after the Vite build that scans the complete output folder and fails when it contains files with those extensions or `data:` URLs of audio or video types. Scanning the folder, rather than the bundler's asset list, also catches files copied unchanged from `public/`, and scanning the content of every emitted file catches small assets inlined as `data:` URLs (ADR-0023 item 4).
- Scope: all UI CSS and the UI build output.
- Why: keeps media files out of the UI bundle, where a later change could play them. Media belongs to the audio process and the cache.

### 11. Runtime tripwire in windows and workers

- Pattern: a tripwire module whose import is the first statement of every window entry module and every Worker bootstrap. An entry module holds no `import.meta` at all: Vite moves the imports of an eager `import.meta.glob` above the module's own imports, and it accepts spellings of that call (comments, parentheses, escapes) that no simple pattern catches. The tripwire replaces each forbidden global of rule 1, plus `navigator.mediaDevices`, with an accessor. The accessor logs `UI_AUDIO_API_ACCESS` with a stack trace, throws in development and test builds (every build except a production build in production mode), and returns `undefined` in release builds. `HTMLMediaElement.prototype.play` is wrapped to reject unless the element is muted and its `data-utai-clock-slave` attribute is `1`, both read through the native accessors taken when the tripwire is installed, so that an element's own properties cannot stand in for them. In a window, the `contentWindow`, `contentDocument` and `getSVGDocument` accessors of frame, object and embed elements trip as well, and every `iframe`, `frame`, `frameset`, `object` or `embed` element that enters the document or a shadow root is reported and removed: every shadow root that `attachShadow` creates is observed, closed ones included, the sweep enters open shadow roots, and the watcher reads the DOM only through the native accessors taken at installation. `setHTMLUnsafe` (of elements and shadow roots) and `Document.parseHTMLUnsafe`, which can create declarative shadow roots, trip.
  - Frames are banned in UI code: `iframe`, `frame` and `frameset` in JSX, in `createElement` calls and in string content (`no-restricted-syntax`), and in HTML (rule 9's html-eslint check).
  - Workers start in one form only: `new Worker(new URL('<literal path>', import.meta.url), ...)` (or `SharedWorker`), or an import whose source is a plain string ending in exactly `?worker` or `?sharedworker`. The local rule `utai/worker-form` reports every other use of `Worker` and `SharedWorker` (through `window.`, `self.` or `globalThis.`, also behind TypeScript wrappers, an alias, `Reflect.construct`, or a URL that is not a literal), any destructured `Worker`, `SharedWorker` or `serviceWorker`, every `serviceWorker` member, every other import (static, dynamic or re-export) whose query names a worker, and `import.meta.glob` calls that name workers. `typeof Worker` in a type is not a use.
  - A CI test (`check_ui_tripwire.py`) asserts that each window entry and each worker of these forms imports the tripwire first. It resolves module paths as Vite does and fails on a path that more than one file could satisfy, on a worker path built at run time, and on a page that it cannot read as browsers do (a script in svg or math content, a CDATA section).
- Scope: the UI runtime in every shell, including the shell of a macOS port, for windows and workers.
- Why: catches dynamic access that static lint misses. A tripwire loaded only at window entry would miss code that runs in workers. A child window, even a same-origin `about:blank` frame, has its own globals, which the tripwire of the parent does not reach; hence the frame ban. Code that reads a frame's window right after inserting it can still reach it once; the report makes that visible, and the shell's mute (rule 12) stays the backstop. A closed declarative shadow root in a page's own markup would hide a frame from the sweep, so pages may not hold declarative shadow roots (rule 9's html-eslint check). A worker started in any other form could escape the CI check of its first import.

### 12. Runtime guard in the shell

- Pattern: WebView2: `put_IsMuted(TRUE)` on every CoreWebView2, plus an `add_IsDocumentPlayingAudioChanged` handler that logs `UI_AUDIO_EMITTED` (ICoreWebView2_8, SDK 1.0.1072.54 or later). Electron: `webContents.setAudioMuted(true)` plus an `audio-state-changed` handler (behaviour under mute unverified). Permission handlers deny microphone, camera and speaker-selection requests.
- Scope: the shell main process, for every window, including pop-outs and component-contributed web UI, if it is ever allowed (open in ADR-0004; see ADR-0015 item 13). The UI package has no part of this rule; it lands with the shell.
- Why: defence in depth for code that lint cannot see. IsDocumentPlayingAudio reports audio even while the webview is muted, so a leak becomes a logged, visible error instead of going unnoticed (https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_8). Whether Electron's `audio-state-changed` event and `isCurrentlyAudible` report audio while the webContents is muted is unverified (https://www.electronjs.org/docs/latest/api/web-contents); gate 11 of ADR-0015 checks it with a tone in a muted test window. The decision is ADR-0015 item 12.

### 13. Device crates stay in the audio engine, decode crates in the engine and the `utau` worker

- Pattern: cargo-deny `[bans]`: deny `cpal`, `wasapi`, `coreaudio-rs` and `symphonia` with `wrappers = ['utai-audio-device']` or `['utai-audio-decode']` as appropriate; deny `asio-sys`, `rodio` and `kira` outright, and deny `creek` with `wrappers = ['utai-audio-engine']`. Also deny the wrapper crates themselves: `utai-audio-device` with `wrappers = ['utai-audio-engine']`, and `utai-audio-decode` with `wrappers = ['utai-audio-engine', 'utai-utau']`, where `utai-utau` is the `utau` worker crate. A CI step runs `cargo tree -i <crate> -e normal` per binary and fails if the shell, core or guardian binaries reach any device or decode crate. A second CI step runs `cargo tree --target x86_64-pc-windows-msvc -i cpal -e normal` and fails if it lists any dependent, so cpal can enter only as a macOS target dependency of `utai-audio-device`.
- Scope: the Rust workspace: the shell main process, core, guardian, audio engine and `utau` worker crates.
- Why: cargo-deny wrappers check only direct dependents (https://raw.githubusercontent.com/EmbarkStudios/cargo-deny/main/src/bans.rs). Without the ban on the wrapper crates, shell or core could reach a device crate through the device wrapper. Device I/O and playback stay in the audio process; shell, core and guardian never decode audio (ADR-0002, ADR-0008). The built-in UTAU resampler runs in the `utau` worker (ADR-0009 item 3), and the candidate code pinned for it is ported onto the Symphonia pin (ADR-0019), so that crate may use the decode wrapper; the device wrapper stays limited to the audio engine. Decoding of timeline sources stays with the engine's single decoder (ADR-0008 item 30); other Rust workers, for example `infer-<lane>`, are not on the decode wrapper list. How a worker such as `infer-<lane>` reads audio input (for cover conversion, ADR-0005 item 5) is not decided yet; the rule changes with that decision. `rodio` and `kira` are engines ADR-0008 did not adopt. Whether disk streaming adopts `creek` is open in ADR-0008, so only the audio engine may depend on it. On Windows the device crate is wasapi, and cpal is not used there; cpal is the candidate for a macOS port, with its asio feature never enabled (ADR-0020 items 2 and 3). ASIO is not offered before recording exists. If it ever is, it is a separate GPLv3-only build whose drivers load in a separate device-host process (ADR-0020 item 6). No crate of the regular build may depend on asio-sys; since cpal's asio feature pulls in asio-sys, the outright ban also keeps that feature off. The `utai-` crate names follow the planned split of the audio crates and the `utau` crate of the planned layout (ADR-0018); the rule changes with them.

### 14. Lock file and version hygiene

- Pattern: every `package.json` dependency is an exact version (reject `^`, `~`, `>=`, `*`, `x` and `latest`). Installs use `npm ci` only. Cargo builds use `--locked`. CI rejects the pre-release and development version strings listed in ADR-0019 item 7 in `Cargo.lock`, `package-lock.json` or `uv.lock` unless the exact version is on the approved exception list. CI fails if any lock file is missing or out of sync.
- Scope: the UI, shell, Rust workspace and Python lane locks.
- Why: the pinning rules and the exception list are owned by ADR-0019. v1 and v2 used caret ranges, and v1 depended on a pre-release package. Planned dependencies publish pre-releases next to stable ones, for example tauri 3.0.0-alpha, Electron 46 alpha, dockview experimental builds, Symphonia alphas and cuDNN .dev builds.

### 15. No same-heap pop-outs

- Pattern: `no-restricted-syntax` bans `CallExpression[callee.object.name='window'][callee.property.name='open']` and dockview's popout-group API (`addPopoutGroup`; check the name against the typings of the pinned dockview 8.11.1) everywhere except the shell's window-manager bridge.
- Scope: all UI TS and TSX.
- Why: ADR-0015 item 5. dockview pop-outs and Electron same-site child windows share the main renderer's JS heap and die with it. Detached panels are OS windows that the shell opens, and their state comes from core.

### 16. No browser storage for state

- Pattern: `no-restricted-globals` and `no-restricted-syntax` ban `localStorage`, `sessionStorage`, `indexedDB`, `caches`, `document.cookie` and `navigator.storage` in UI code, also in computed form (`document['cookie']`).
- Scope: all UI TS and TSX.
- Why: settings and layouts live in `config/` through core (ADR-0015 item 4, ADR-0014). v2 kept UI settings in WebView local storage, which tied them to a browser profile of about 170 MB. A browser profile that a newer runtime has opened also blocks a runtime rollback (ADR-0015 item 8).

### 17. IME-safe Enter

- Pattern: a custom ESLint rule flags any `keydown` or `keypress` handler that compares the key with Enter (`key` or `code` `'Enter'` or `'NumpadEnter'`, or `keyCode`, `which` or `charCode` 13, with `===`, `==`, `!==` or `!=` either way round, or as a `switch` case; the value may be a `const` or an `enum` member of the same file, and any member named `Enter` or `NumpadEnter` counts, because a constant of another module cannot be resolved) unless the same handler first checks the composition flag and `keyCode === 229`; the guard skips the key when either holds. Both checks must come before the Enter comparison in the handler's source. Which flag counts depends on the event the handler receives:
  - A handler passed through a JSX prop (`onKeyDown`, `onKeyPress` and their Capture forms) or an object property of those names receives React's synthetic keyboard event, which has no `isComposing` (ADR-0023). It must read `e.nativeEvent.isComposing` (`e.nativeEvent.isComposing || e.keyCode === 229`): directly, through a variable that holds `e.nativeEvent`, or destructured from it. `e.isComposing` does not count.
  - A handler attached with `addEventListener('keydown' | 'keypress', ...)` or assigned to `onkeydown` or `onkeypress` receives the DOM event and must read `e.isComposing` (`e.isComposing || e.keyCode === 229`).
  - A function that is not attached in its file is checked by its type. A first parameter (after a `this` parameter) typed as React's `KeyboardEvent` (imported from `react`, through a React namespace or through a type alias), or a function typed as React's `KeyboardEventHandler` (by a variable annotation, `satisfies`, `as`, or a type argument of the call that receives it), is a React handler. A first parameter typed as the DOM's `KeyboardEvent` is a DOM handler. A keyboard event type that comes from another module cannot be resolved in the file, so either flag counts. A type that is not resolved itself is read through its type arguments (`Readonly<KeyboardEvent>`). A function attached in its file only to other events (`onKeyUp`, `addEventListener('keyup', ...)`, `onclick`) is not checked by its type.
  - The rule follows a handler name to its definition in the same file, a function declaration or a variable initialised with a function (also through a wrapper such as `useCallback`), but not through a parameter or a destructured name: a prop passed through is checked where it is defined. Where a handler is attached decides over its type, and the order in the file does not matter. A handler defined in one file and attached in another is checked by its type where it is defined.
- Scope: all UI TS and TSX, especially lyric and text entry in the piano roll.
- Why: v2's lyric box committed the lyric on Enter without a composition check. WebKit enabled a fix for the order of the confirming Enter in 2026-04 (bug 311717), and a change filed in 2026-06 (bug 317127) turned it off again after regression reports. Current Safari therefore most likely still delivers the events out of order (see https://bugs.webkit.org/show_bug.cgi?id=165004, a duplicate of bug 311717). Bake-off gate 1 of ADR-0015 checks the behaviour.

## Implementation

The rule data and local rules are in `ui/lint/`, the runtime tripwire in `ui/src/tripwire/`, and the positive controls in `ui/tests/lint-controls/`. The `no-restricted-syntax` selectors of these rules run in local copies of that ESLint rule (`utai/syntax-*`), one for each kind of check, so that a group of files can switch one kind off without dropping the others. [ci.md](ci.md) (section "UI checks") describes how they run, the Python checks of rules 6, 9 and 11, and the controls that show each rule firing.

## Related decisions

- ADR-0008: native audio engine; the UI makes no sound.
- ADR-0013: the error-code table is ADR-0013 item 14, and `UI_AUDIO_EMITTED` is ADR-0013 item 4b. `UI_AUDIO_API_ACCESS` is defined by rule 11 and enters that table.
- ADR-0015: UI shell; muted webviews, Content Security Policy, local content only, bake-off gates.
- ADR-0016: design system; its item 14, the UI lint list, is replaced by ADR-0023 item 3.
- ADR-0019: pinned dependencies, the pre-release exception list and the self-updater ban.
- ADR-0020: audio device layer.
- ADR-0023: UI framework and build tool (React with Vite) and the UI lint list.
