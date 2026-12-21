# ADR-0019: Pinned dependencies: nothing nightly or self-updating

- Status: Accepted; items 1 and 6 superseded by ADR-0024; item 14 superseded by ADR-0026
- Owner review: 2026-12-07, item 13 confirmed
- Date: 2026-12-06

## Context

The owner set one rule for the whole stack: the implementation language is free, but the product must not depend on anything nightly, pre-release or self-updating, or on anything else whose version cannot be held fixed.

Lessons from UTAI (v1) and UtaiSynthesizer (v2):

- v2 ran all of its audio in the evergreen WebView2 runtime, which updated itself underneath the app and could never be pinned. The related commits of the work against the browser run from 2026-05-18 to 2026-11-30; the owner stopped that work on 2026-12-05. Browser audio changed between versions in ways the app could not control (ADR-0008).
- v2 set no webviewInstallMode, so Tauri's default Windows installer mode would install the evergreen runtime. v2 also shipped tauri-plugin-updater, a self-updater.
- v2 declared npm dependencies with caret ranges and Tauri as "2" in Cargo.toml. It had no rust-toolchain file, only a minimum Rust version. v1 declared Electron with a caret range and required a pre-release Python package.
- v2 called ONNX Runtime (ORT) through a release candidate of the ort crate with its default features on, so its lock carried the crate's machinery for downloading binaries at build time.
- v2's AMD runtime pack was built from rolling TheRock nightlies (ADR-0011).
- v2 neither shipped the VC++ runtime nor linked the C runtime statically (from its build configuration).

External facts as of 2026-12 (the planned stack):

- Three planned dependencies exist only as pre-releases. The ort crate has only release candidates; the latest is 2.0.0-rc.15 (2026-10-19). The Windows ML APIs that update execution providers (EPs) need SDK 2.9.42-experimental; the newest stable SDK is 2.6.93 (2026-12-01). The ORT WebGPU plugin EP declares "Development Status :: 4 - Beta".
- AMD's TheRock, which v2 used through rolling nightlies, has a stable channel with Windows torch (therock-10.2, 2026-11-18; ADR-0010).
- Many planned dependencies publish pre-releases next to their stable line: tauri 3.0.0-alpha, Electron 46 alpha, dockview 0.0.0-experimental-* builds, Symphonia 0.6.0-alpha, rubato 1.0.0-preview, Microsoft.ML.OnnxRuntime 1.28.0-rc.1 on NuGet, the WebView2 SDK prerelease line, Node v27 alpha, .dev builds of onnxruntime-gpu on Microsoft's Azure CUDA 12 feed, and cuDNN .dev builds on PyPI (no Windows wheels). A version range or a free package index can pull one in.
- Self-updating parts: the WebView2 Evergreen runtime; Tauri's default Windows installer mode (downloadBootstrapper), which installs it; tauri-plugin-updater, Electron's autoUpdater and electron-updater; `uv self update` for a uv from its standalone installer, and uv's default automatic Python downloads; and Windows ML catalogue EPs, which update themselves system-wide in the background.
- Build-time downloads: the ort crate's default features include download-binaries. cpal's asio feature, when CPAL_ASIO_DIR is unset, downloads the ASIO SDK from an unpinned address into the system temp directory and checks no hash.
- Toolchain overrides: `cargo +toolchain` and RUSTUP_TOOLCHAIN take precedence over rust-toolchain.toml, whose channel field accepts an exact major.minor.patch version. Rust 1.100.1 (2026-11-27) reverted a change that had broken stable code.
- System-managed runtime: ORT's DLL imports MSVCP140 and the api-ms-win-crt DLLs. Microsoft requires the installed VC++ Redistributable to be the same as or later than the MSVC build tools used. rust-toolchain.toml does not pin the MSVC toolset or the Windows SDK, and C code built through cc (rquickjs-sys, libopus, and WORLD if the built-in resampler takes the WORLD-family or straycat-rs route of ADR-0009) uses whatever the build machine has.
- Upstream availability: the microsoft/onnxruntime GitHub repository has returned 404 since about 2026-11-17 (cause unverified; ADR-0010). Microsoft promises to host only the most-patched build of the latest and second-latest WebView2 majors (five majors were still offered on 2026-12-10), and a new major arrives every 2 weeks. GitHub limits one release asset to 2 GiB; the frozen torch 2.14.1 cu126 wheel is larger (ADR-0011).
- Layers we cannot pin: GPU drivers; the Windows audio stack and audio-session state (a Volume Mixer mute persists across restarts by default, per-app device preferences exist, and communications ducking applies); Windows ML EPs; the VC++ runtime on the user's machine; and enterprise policies and WEBVIEW2_* environment variables that change web-engine behaviour, including which runtime folder loads (ADR-0015). v2 never checked whether a policy had changed a web-engine audio setting it relied on.

## Decision

### The rule

1. The implementation language is not fixed by this rule. Nothing nightly, pre-release or self-updating is used, in the product or in its build, except as item 2 allows, and nothing whose version can change without our action. Every dependency is pinned to an exact version and, where its package system allows, to a hash. (superseded by ADR-0024)
2. A dependency that exists only as a nightly or pre-release build may be used only when all of these hold: it is pinned to one tested build, mirrored by us, labelled experimental, optional and never a default, and it never follows a nightly channel. Such a use needs an entry on the exception list of item 7. A pre-release is never chosen when a stable release exists.

### Toolchains and lockfiles

3. Rust uses the stable channel only, with no nightly features. rust-toolchain.toml pins the exact patch version (currently 1.100.1), with its components and targets. CI asserts that `rustc -V` equals the pin and that RUSTUP_TOOLCHAIN and RUSTC_BOOTSTRAP are unset, and every build uses `--locked`. Cargo.lock is committed.
4. npm dependencies use exact versions: no `^`, `~`, `>=`, `*`, `x` or `latest`. Installs run `npm ci` only, and package-lock.json is committed. The Node.js version of the UI build is pinned in `engines` and in a toolchain file.
5. Python lane dependencies are locked in uv.lock with a hash for every artefact, and uv itself is a hash-pinned binary that never updates itself (ADR-0011).
6. The MSVC toolset and Windows SDK versions of the build machines are recorded and asserted in CI, like the Rust version. The VC++ runtime ships app-local, or Rust binaries link with `+crt-static`. Processes that load ORT need the VC++ runtime DLLs app-local in any case (inferred; ORT imports MSVCP140). The system VC++ runtime version is probed and logged at start (item 11). (superseded by ADR-0024)

### Enforcement

7. CI rejects pre-release and development version strings (`-alpha`, `-beta`, `-rc`, `-experimental`, `-preview`, `-next`, `.devN`, `0.0.0-experimental-*`) in Cargo.lock, package-lock.json and uv.lock, unless the exact version is on the approved exception list. CI also fails when a lockfile is missing or out of sync (docs/dev/ui-audio-lint.md, rule 14). An entry on the list must meet item 2. Dependencies whose package metadata declares a pre-release status (for example Beta), which the version-string check cannot see, are added to the list when they are introduced, by review. Of the dependencies planned on 2026-12-06, none needs an entry: our own binding replaces the ort crate, and the Windows ML EP update APIs are not used (both ADR-0010). The ORT WebGPU plugin EP declares Beta status; if the experimental webgpu lane ships it, it needs an entry and must meet item 2.
8. No self-updater is linked or shipped. cargo-deny bans tauri-plugin-updater. An npm denylist over the UI and shell package.json files and lockfiles bans @tauri-apps/plugin-updater, electron-updater and update-electron-app, and a lint bans Electron's autoUpdater (docs/dev/ui-audio-lint.md, rule 7). Tauri's webviewInstallMode is set to fixedRuntime explicitly, so no installer pulls in the evergreen runtime (ADR-0015). Updates of the product come only through the launcher (ADR-0018).
9. Release builds run with network access denied, after every dependency has been vendored or fetched by hash. This catches build-time downloads such as the ort crate's download-binaries feature and cpal's ASIO SDK fetch.
10. Every runtime binary we ship is kept in our own archive with its hash: WebView2 Fixed Version cabs, Electron zips with their SHASUMS files, ORT sources and binaries, plugin EP packages, Python wheels (including the torch wheels over 2 GiB), the python-build-standalone (PBS) archive and the uv binary. Where the archive is hosted, and for how long, is decided together with distribution (ADR-0018). Until then the maintainers keep local copies with their hashes.

### Layers we do not control

11. Layers that we cannot pin are probed and logged at start, and problems in them stay diagnosable:
    - GPU drivers, Windows ML EPs and the DirectML.dll version (ADR-0010);
    - the OS audio stack, logged at every stream open (ADR-0020 item 19), and audio-session state (a persisted mute, a per-app device preference, communications ducking), which the engine watches and shows as a reason for silence (ADR-0020 item 17);
    - the VC++ runtime (ADR-0025 item 1);
    - enterprise policies and environment variables that change web-engine behaviour; the shell reads and logs the WebView2 policy values under HKLM and HKCU at every start (ADR-0015 item 8).

    A probe that fails is logged as unknown with its error code, never omitted. Where a fallback exists, it is taken visibly and logged as a fact (ADR-0010, ADR-0013); nothing degrades silently.

### Upgrades

12. An upgrade of any pinned dependency is our own planned change. It lands only after the automated tests of the area it touches pass, for example the engine acceptance tests (ADR-0008), the lane self-tests and capability measurements (ADR-0010, ADR-0011) and the shell's runtime update drill (ADR-0015). Security updates of the bundled web engine follow the policy of ADR-0018.

### The macOS port

13. No exception is made for the macOS port: it does not use the system WKWebView (owner decision, 2026-12-07) and also uses a bundled web runtime whose version we pin. The shell layer stays thin and replaceable, because the UI is web code that reaches core through the protocol (ADR-0003). A macOS port can therefore use Electron even if Windows uses Tauri; the project recommends Electron for it (ADR-0015 item 14).

### Pinned stack as of 2026-12-06

14. The tables below record the pins chosen on 2026-12-06 and the risk rating (low, medium or high) from the dependency research. Dates are release dates. From then on, the lockfiles and toolchain files in the repository are the source of truth, and a pin changes only through item 12. Versions named in these tables, and in the Decision text of other ADRs that give no other date, record the pins of 2026-12-06. A planned upgrade under item 12 changes the lockfiles and toolchain files and needs no superseding ADR, unless it changes a rule. (superseded by ADR-0026)

Build toolchains:

| Dependency | Pin | Risk | Note |
| --- | --- | --- | --- |
| Rust toolchain | `channel = "1.100.1"` in rust-toolchain.toml (2026-11-27); `cargo build --locked` | low | 1.100 is the floor: it stabilised the child main-thread handle that the create-suspended, assign-to-job, resume pattern needs (ADR-0002). 1.100.1 fixed a regression in stable code, so the patch level is pinned. |
| MSVC toolset, Windows SDK, VC++ runtime | Exact versions recorded at CI setup and asserted per build; the versions are not researched yet (unverified) | medium | System-managed. ORT imports MSVCP140, and the installed redistributable must be at least as new as the build tools. |
| Node.js (UI build) | v26.14.0 LTS (2026-11-30), pinned in `engines` and a toolchain file; `npm ci` | low | Electron 45 embeds its own Node 24. |

Audio engine (ADR-0008, ADR-0020):

| Dependency | Pin | Risk | Note |
| --- | --- | --- | --- |
| wasapi (Windows audio backend) | =0.28.0 (2026-11-28, MIT), vendored | medium | Four breaking minor releases from 2026-10-01 to 2026-11-28. Logs through the log crate on every render call, so the static maximum log level is set (ADR-0008). |
| cpal | Not used on Windows. For the macOS port: an exact release chosen when the port starts, vendored, with the asio feature never enabled | medium | 0.18.2 (2026-08-16) leaves render-buffer content undefined at stream start and leaks an MMCSS registration with its realtime feature. Issue #1402 (opening the default device fails until restart) was still present on the master branch on 2026-12-05. The unreleased master branch has breaking changes. Its CoreAudio minimum is macOS 14.2. |
| Symphonia (decoding) | =0.6.1 (2026-08-13, MPL-2.0), explicit feature list, vendored | medium | 0.6.0-alpha.1 and alpha.2 exist, so the pin is exact. No Opus, HE-AAC or WavPack decoder and no RF64/W64 support; we write our own RF64/W64 reader and writer. |
| opus-rs (preferred Opus codec) | =0.1.42 (2026-11-10, BSD-3-Clause), adopted only after our interop tests pass | high | First release 2026-02-28, 40 releases since, interop claims self-reported. Fallback: the opus crate =0.4.0 (2026-08-23), which binds C libopus through opusic-sys (C build pinned and vendored), with ogg =0.9.2 (2025-01-12, BSD-3-Clause). |
| rtrb (SPSC ring) | =0.4.1 (2026-10-25, MIT OR Apache-2.0), vendored | low | 0.3.6 was published the same day; versions are not mixed. |
| rubato (resampler) | =5.1.0 (2026-11-12, MIT OR Apache-2.0) | medium | Four major versions in 2026. Selects SIMD paths at run time, which affects cross-machine golden hashes (ADR-0008). |
| flacenc (candidate FLAC export encoder) | =0.5.1 (2025-12-18, Apache-2.0), adopted only after its output passes the check in the note | low | The FLAC export encoder is open in ADR-0008. Adoption check: the encoder's output, decoded with Symphonia, matches the input samples exactly. |
| ebur128 (loudness) | =0.1.11 (2026-10-26, MIT) | low | Checked against the EBU loudness test signals within 0.1 LU. |
| assert_no_alloc (debug and CI only) | =1.1.2 (2021-08-03, BSD-1-Clause), vendored | low | Dormant since 2021 and test-only. A counting global allocator of our own is the alternative. |
| audio_thread_priority | Not used | low | It joins the MMCSS task "Audio" instead of "Pro Audio" and logs and formats strings on the audio thread; the engine calls the MMCSS functions directly. |

Crash capture for every Rust process (ADR-0013):

| Dependency | Pin | Risk | Note |
| --- | --- | --- | --- |
| crash-handler, minidumper, minidump-writer | =0.8.1 (2026-09-25), =0.11.0 (2026-07-20), =0.14.0 (2026-11-17) | low | Every bump reruns the crash drills (ADR-0013). |

Shell and UI (ADR-0015, ADR-0016):

| Dependency | Pin | Risk | Note |
| --- | --- | --- | --- |
| Tauri 2 (shell candidate) | tauri and tauri-runtime-wry =2.13.0 (2026-11-28), wry =0.58.2 (2026-11-26), tao =0.38.0 (2026-11-24), webview2-com =0.39.1; npm @tauri-apps/api and @tauri-apps/cli exactly 2.13.0 | medium | wry 0.58.1 is yanked. The `unstable` feature is not enabled. 3.0.0-alpha releases are not tracked. webviewInstallMode is set to fixedRuntime explicitly. MSRV 1.92. |
| WebView2 Fixed Version runtime | 158.0.4370.61 (2026-12-03), expanded into `app/<version>/webview2` with a sha256 per file | high | A new major every 2 weeks, and Microsoft promises to host only the latest two, so every shipped runtime is archived (item 10). 21 Windows Stable security releases from 2026-09-02 to 2026-12-03, 3 of them for exploits in the wild. From runtime 159 the ACL grant is needed on Windows 10 and 11. No UNC paths. The guardian controls the WEBVIEW2_* environment variables, and the shell checks the policy values at every start (ADR-0015 item 8). Updates on Windows 10 22H2 until at least October 2028. Licence text not checked (unverified). |
| Electron (shell candidate) | electron =45.6.1 (2026-12-03; Chromium 156, Node 24); assembled by our own script (`tools/dev/electron_package.py`) with @electron/asar =4.3.4, @electron/fuses =2.1.3 and resedit =3.1.1 | medium | Majors every 8 weeks, three supported. Each Electron major takes every 4th Chromium major, so its security fixes are backports (inferred). 375.1 MB unpacked on Windows (158.65 MB zip). No electron-builder: our script needs no network and gives the same bytes for the same input. Never the portable target, never autoUpdater or electron-updater. |
| dockview (docking) | =8.11.1 (2026-12-03, MIT) | medium | 46 stable releases in the 365 days to 2026-12-06 and four majors in 2026. Wrapped behind our own layout adapter and layout schema. The experimental dist-tag is never installed. Its same-heap pop-out is not used. |
| Fluent (i18n) | fluent-bundle =0.16.0 and fluent =0.17.0 (Rust); @fluent/bundle 0.19.1, @fluent/syntax 0.19.0 and @fluent/langneg 0.7.0 (npm), all exact | low | No release in the last 365 days; Fluent Syntax 1.0 has been frozen since 2019. |
| rquickjs (script host) | =0.15.0 (2026-11-27, MIT), vendored with its bundled QuickJS-NG C sources | medium | The bundled QuickJS-NG version is unverified. Engine security fixes are tracked by hand. |

Inference runtimes (ADR-0010):

| Dependency | Pin | Risk | Note |
| --- | --- | --- | --- |
| ort crate | Not used; our own thin binding over the ORT C API replaces it (ADR-0010) | high | Only release candidates exist. Its default features include download-binaries. |
| ORT, dml lane | Microsoft.ML.OnnxRuntime.DirectML 1.24.4 (2026-03-17) and Microsoft.AI.DirectML 1.15.4 (2024-10-28), sha256 per file, mirrored | medium | DirectML is in maintenance mode: no ORT DirectML release after 1.24.4 and no redistributable release since 2024-10-28. The DirectML.dll version is logged. |
| ORT, cuda13 lane | onnxruntime-gpu 1.32.0 (2026-11-13) and nvidia-cudnn-cu13 9.29.0.40 (2026-12-02), exact with hashes, mirrored | medium | The upstream GitHub repository returns 404, so sources and binaries are mirrored. cuDNN .dev builds exist on PyPI (no Windows wheels). Driver R580 or newer. |
| ORT, cuda12-legacy lane | onnxruntime-ep-cuda12 0.4.0 win_amd64, sha256 094b3e56ed3ab46148055548342580e14dc5470f154c380c7170c192c7b2a69b, from Microsoft's Azure Artifacts feed onnxruntime-cuda-12; nvidia-cudnn-cu12 9.10.2.21 (2025-06-06) | high | The feed also hosts .dev builds, so it is used only through hash-pinned locks. Fallback: the CUDA 12 onnxruntime-gpu 1.29.0 from the same feed (sm_61 coverage unverified). The release date of 0.4.0 is unverified. End-to-end runs on Pascal are not verified yet; R580 is Pascal's last driver branch. |
| OpenVINO, intel lane | openvino 2026.5.0 (2026-11-30) and onnxruntime-ep-openvino 1.8.1 (2026-10-26), pinned as one tested set with the lane's ORT version | medium | Plugin-EP packaging is new in 2026, so ABI compatibility with the lane's ORT version is tested. Its cache is redirected into the data root. |
| Windows ML (optional, Windows 11 24H2 or later) | Microsoft.Windows.AI.MachineLearning 2.6.93 (2026-12-01, stable); optional acceleration only; EP versions probed and logged through ExecutionProvider.PackageId | high | Catalogue EPs update themselves system-wide. The EP update and minimum-version APIs need 2.9.42-experimental and are not used. |
| ORT WebGPU plugin EP | onnxruntime-ep-webgpu 0.6.0 (2026-11-16), experimental webgpu lane only | high | Its package declares Beta status. Never a default (item 2). |

Python and training (ADR-0011):

| Dependency | Pin | Risk | Note |
| --- | --- | --- | --- |
| python-build-standalone | Release 20261201, cpython-3.12.16 x86_64-pc-windows-msvc install_only (47,528,372 bytes), checked against the release's SHA256SUMS | low | Windows binaries of tag 20260901 were not Authenticode-signed; 20261201 was not checked. |
| uv (installer only) | =0.13.13 (2026-12-04), binary from the wheel or zip, pinned by sha256 | medium | 101 releases in a year, and minor versions carry breaking changes. Never self-updated; no automatic Python downloads; locks generated with exclude-newer (ADR-0011). |
| torch, NVIDIA lanes | cuda13: torch 2.15.0+cu132 (2026-10-28). cuda12-legacy, frozen: torch-2.14.1+cu126-cp312-cp312-win_amd64.whl, sha256 97e3bc87ea74367518b740d912a7f5259c25a3c8115bf5916abee1d53ff115a4 (2,602,768,778 bytes, 2026-09-30) | medium | 2.14.1 cu126 is the last build with Pascal and gets no further fixes. It is larger than GitHub's 2 GiB asset limit, so any hosted copy is split into parts (ADR-0018 item 17). |
| TheRock, amd-rocm lane (experimental) | Stable release therock-10.2 (2026-11-18): torch 2.15.0+rocm10.2.0 cp312 win_amd64 and the device wheels for gfx1030, gfx1035, gfx1100 and gfx1201, exact local versions and hashes, per-package index rules, mirrored | medium | The stable index also serves generic packages and several ROCm builds of the same torch version. An installable package does not prove that the runtime works, so each gfx target is validated. |

Later phases and UTAU (ADR-0008, ADR-0009):

| Dependency | Pin | Risk | Note |
| --- | --- | --- | --- |
| CLAP SDK and clack-host (later mixing and extensions phase) | CLAP tag 1.2.11 (commit authored 2026-12-02), headers vendored; clack-host =0.2.0 (2026-09-12) | medium | clack's APIs can still break. Plugin-host processes never open an audio device. |
| VST3 SDK and vst3 crate (later mixing and extensions phase) | SDK tag v3.8.1_build_84 (2026-08-11, MIT), vendored; vst3 =0.3.0 (2025-12-07) | medium | The VST logo may be used only under Steinberg's guidelines. |
| WORLD and straycat-rs (candidate for the built-in UTAU resampler, if ADR-0009 chooses the WORLD-family or straycat-rs route; open there) | WORLD tag v1.0.1 and straycat-rs v1.1.0 (2025-02-19), both vendored, with bindings of our own | medium | rsworld and rsworld-sys (a single 2019 release) are not used. The code is ported onto our Symphonia and rubato pins and checked with golden-output tests against straycat-rs v1.1.0. |
| ASIO SDK | Not used before recording exists (ADR-0020) | high | If ASIO is ever built, the SDK zip is vendored and hash-checked, with a file allow-list (ADR-0020). |
| oxisynth (only if v2's SoundFont sampler is reused) | =0.1.0 (2025-05-25, LGPL-2.1), its only release | high | LGPL release obligations; it panicked on bad files in v2 (ADR-0008). |

## Consequences

Easier:

- Nothing in the product changes unless we change it, apart from what the MSVC toolset and Windows SDK of the build machine contribute, which are reported, not pinned (ADR-0024). A report names the exact version of every part that ran, including the layers we cannot pin (item 11).
- A release can be rebuilt from the repository, the vendored sources and the archive, with no network access (items 9 and 10).
- A runtime that misbehaves after an upgrade can be rolled back, because the previous build stays in the archive and the launcher keeps the previous version (ADR-0018).

Harder:

- Every upgrade is our work: we watch upstream releases and security advisories ourselves, including the 2-week web-engine train (ADR-0018).
- The archive grows by gigabytes for every lane and every runtime version, and its hosting is open until distribution is designed.
- Frozen pins get no upstream fixes: the dml lane on ORT 1.24.4 and the cuda12-legacy lane on torch 2.14.1 cu126 (ADR-0010).
- We maintain our own ORT binding (ADR-0010) and, if the built-in resampler takes the WORLD-family or straycat-rs route (ADR-0009), our own WORLD bindings. Vendored C builds (QuickJS-NG, the libopus fallback, and WORLD on that route) depend on the MSVC toolset of the build machine, which is reported, not pinned (ADR-0024).
- Fast-moving dependencies (wasapi, rubato, dockview, uv, Tauri) fall behind upstream between planned upgrades, and a catch-up may bring several breaking changes at once.
- GPU drivers, Windows ML EPs, the OS audio stack and enterprise policies stay outside our control. We can only probe, log and fall back.

Risks and how we watch them:

- An unpinned path slips in (a transitive dependency resolved from a range, a build script that downloads). The lockfile checks of item 7 and the network-denied release builds of item 9 catch it.
- Upstream artefacts disappear, as ORT's GitHub repository did and as older WebView2 majors do. The archive of item 10 keeps what we ship.
- The exception list grows into a loophole. Every entry must meet item 2.
- Pins age. Security fixes for pinned dependencies arrive only through our own upgrades. The web engine has a deadline (ADR-0018); other dependencies do not have one yet (see Open questions).

## Alternatives considered

- Version ranges and continuous updates (v1 and v2). Rejected by the owner's rule: versions would change without our action.
- An evergreen or system-managed web runtime on Windows. Rejected: this is the failure that ended v2's browser audio. For a macOS port, see item 13.
- Nightly Rust or nightly features. Rejected by the owner's rule.
- The ort crate as a documented pre-release exception. Rejected: our own thin binding over the versioned ORT C API avoids the exception (ADR-0010).
- A self-updater library (tauri-plugin-updater, Electron's autoUpdater, electron-updater). Rejected: they update the app by themselves; updates go only through the launcher (ADR-0018).
- Relying on the VC++ Redistributable installed on the user's machine. Rejected: it is system-managed, and it must be at least as new as our build tools.
- The Windows ML EP update APIs. Rejected: they need a pre-release SDK (ADR-0010).
- Tauri on macOS with the system WKWebView as a documented exception for the community port. Not chosen: WKWebView is updated with the OS, cannot be pinned, and gets no WebKit updates on unsupported macOS versions; the owner ruled it out on 2026-12-07 (item 13).

## Open questions

- Which binaries other than those of ADR-0025 item 2 ship the VC++ runtime app-local, and which link the C runtime statically (with `+crt-static` or as in ADR-0025 item 2). ORT's DLLs import MSVCP140, so every lane that loads ORT needs the runtime DLLs whatever the Rust binaries do (inferred). The redistribution terms for an app-local runtime are still to be checked.
- How an entry is approved for the exception list, and where the list lives in the repository.
- Where the archive is hosted and how long it keeps each version. This is decided with distribution (ADR-0018).
- Whether dependencies other than the web engine get a security-update deadline.
- Where vendored sources live: committed to this repository, kept in a copy outside it, or fetched by hash. Several pins in the tables above are vendored, and item 9 builds releases only from vendored or hash-fetched dependencies, but the list of repository content in ADR-0022 item 11 names no third-party sources. The prototype phase measures the size of the vendored sources.
- Which ORT build the cpu lane uses, and its exact pin. ADR-0010 item 8 names only "ORT CPU" for that lane, and the inference table above has no row for it. The choice can change the lowest API version in use, against which the binding of ADR-0010 item 18 is generated.
- Which packages and exact versions supply the CUDA runtime libraries, such as cudart and cuBLAS, that the cuda13 lane needs besides ORT and cuDNN. The cuda13 row of the inference table above pins only onnxruntime-gpu and nvidia-cudnn-cu13, and ADR-0010 item 9 rules out a CUDA Toolkit that the user installed. The prototype phase lists the DLLs that the lane's CUDA execution provider depends on before any of them is pinned.
