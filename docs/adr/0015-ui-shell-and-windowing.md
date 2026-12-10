# ADR-0015: UI shell and windowing

- Status: Accepted
- Owner review: 2026-12-08, item 11b amended by the owner
- Owner review: 2026-12-07, item 14 confirmed
- Date: 2026-12-06

## Context

UtaiEditor runs as a set of supervised processes (ADR-0002). The UI shell is the part the user sees. The UI code built on top of the shell is costly to rewrite, even though core does not depend on the shell. Both earlier projects show that crash isolation comes from how the processes are split, not from which toolkit draws the window.

Lessons from the earlier projects:

- UTAI (v1) used Electron with one resident Python sidecar. When the sidecar died, the shell showed a dialog with the last lines of stderr and then quit as a whole. Nothing restarted it.
- UtaiSynthesizer (v2) used Tauri. The Rust engine ran inside the shell's main process with `panic = "abort"` in release builds, so a backend panic removed the window. The quit and save flow belonged to the frontend, so a dead renderer left no way to save.
- v2 registered no WebView2 process-failure handler. Tauri offers none out of the box.
- v2 used the evergreen WebView2 runtime. The runtime updated itself under the app. On one new major version, export and preview hung on some files (a WAV with an SMV0 chunk and very short audio); the cause inside the browser is unverified. The test setup had to pin runtime builds by hand. A user data folder that a newer runtime has opened blocks a rollback, so v2 had to give its pinned copy of runtime 157 a separate user data folder.
- v2 set no `webviewInstallMode` and shipped `tauri-plugin-updater`, a self-updater.
- v2 sent large binary payloads over the shell IPC. The shell IPC chose its transport at run time, and a large request fell back without notice to a path that encoded the bytes as a JSON number array. On the first real export the window vanished without a message. Renderer memory exhaustion is the inferred cause, not observed.
- v2 kept UI settings in WebView local storage. This tied the settings to a browser profile of about 170 MB.
- v2's lyric box committed the lyric on Enter without checking the IME composition state.
- v2's layout was a bottom dock with a maximise toggle. UtaiEditor needs panels that can be dragged out into separate windows (several monitors) and a layout that the user arranges.

External facts as of 2026-12:

- Tauri 2.13.0 (2026-11-28) is current. Child webviews inside one window are still behind the `unstable` feature. Several top-level windows are the stable path; each has its own JS context. Tauri's default Windows installer mode (`downloadBootstrapper`) installs the evergreen runtime.
- The WebView2 Fixed Version runtime can ship inside an application's own folder and is never updated automatically. Tauri states about 180 MB in the installer; Microsoft states over 250 MB unpacked. The app has to ship engine security updates itself. Fixed Version cannot run from a network or UNC path. Fixed Version 158.0.4370.61 (2026-12-03) is offered for download.
- Microsoft's distribution page (updated 2026-10-02) says that unpackaged apps on Windows 10 that use Fixed Version 120 or later need an AppContainer ACL grant, and that Windows 11 is unaffected. The WebView2 Runtime 159 release notes (2026-11-21) make the grant mandatory for app-managed, unpackaged Fixed Version runtimes on Windows 10 and Windows 11. They also state that WebView2 stopped silently disabling AppContainer for such deployments.
- Since Edge 152, a new Stable major ships every 2 weeks (155 on 2026-10-08 through 158 on 2026-11-19; 159 in the week of 2026-12-10). Microsoft's distribution guide promises only the most-patched build of the latest and second-latest majors (the download page still offered five majors, 154 to 158, on 2026-12-10), so we must archive every runtime we ship. From 2026-09-02 to 2026-12-03 there were 21 Windows Stable security releases, 3 of them for exploits in the wild.
- `WEBVIEW2_*` environment variables and HKLM or HKCU WebView2 policy registry values override the runtime folder (`browserExecutableFolder`) and the user data folder, and add browser arguments. The registry is consulted only when no environment override exists.
- Edge and the WebView2 Runtime receive updates on Windows 10 22H2 until at least October 2028.
- Electron 45.6.1 (2026-12-03) bundles Chromium 156, while Edge Stable is on 158. Each Electron major takes every 4th Chromium major, so Electron's security fixes are backports (inferred). Electron ships a new major every 8 weeks and supports only the latest three. It reports lost renderer and child processes with a reason and includes crashpad. Electron 45.6.1 for Windows x64 is a 158.65 MB zip and 375.1 MB unpacked; electron.exe alone is 250.8 MB. The electron-builder "portable" target unpacks itself into the temporary directory.
- On macOS and Linux, Tauri uses the system web view (WKWebView, WebKitGTK), whose version the app cannot pin. WebKit enabled a fix for the order of the IME confirming Enter in 2026-04 and turned it off again in 2026-06 after a regression. Current Safari therefore most likely still delivers the events out of order (read from WebKit bug records; Safari itself was not tested).
- Canvas `lang`, which per-language Han glyphs on a canvas need, is supported in Chrome 136 and Firefox 151. WebKit has a fix that is listed as preview.
- dockview 8.11.1 (MIT, maintained) and similar web docking libraries pop panels out through `window.open`. Such a popout shares the JS heap of the main renderer and dies with it.
- No reliable 2026 memory comparison between the two shells was found. The only primary Windows measurement (2022) showed WebView2 at or above Electron, so "Tauri is lighter" is not assumed.
- Design notes of UtaiSynthesizer (v2) cite a GPU compositor black screen under Electron on a recent NVIDIA GPU generation as one reason for leaving Electron (UTAI (v1) used Electron). The cause was never recorded; the report is unverified, and so is whether current Electron still shows it.

The owner's principle is that nothing the product depends on may change its version by itself (ADR-0019). For the shell on Windows this means a bundled web runtime at a version we pin. The owner decided on 2026-12-07 that a macOS port does not use the system web view; it also uses a bundled web runtime at a version we pin (item 14).

The owner decided on 2026-12-06 that Electron is not ruled out. Tauri 2 with the Fixed Version WebView2 runtime and Electron are both prototyped and compared by the gates below. This ADR records what holds whichever shell wins, and the bake-off with its gates. The winner will be recorded in a new ADR.

## Decision

Settled now, whichever shell wins:

1. The UI holds no state that cannot be recovered. Document state, undo history and settings live in core (ADR-0002, ADR-0007). Any window or renderer can be rebuilt at any time and pulls its state from core.
2. The piano roll, the node workflow, the mixer and the log are dockable panels. Each can be detached into a real OS window, for example on a second monitor.
3. Each window has its own renderer process, so that a crash in one window does not affect the other windows. This is the intended design; bake-off gate 3 verifies it on both candidates.
4. Layouts (dock positions and window positions) are user configuration stored under `config/` (ADR-0014), not in WebView storage. A user can save several layouts and switch between them.
5. dockview is the docking library inside a window. Its built-in same-heap popout is not used for detaching. A detached panel is a new OS window that the shell opens, and its state goes through core.
6. A failed renderer or browser process is handled by its kind: reload or recreate (ADR-0013). If the shell's main process dies, the guardian acts as ADR-0002 item 3 defines.
7. Any hop inside the shell, from a renderer to the shell's main process, carries the same generated message types as the protocol of ADR-0003, never hand-written string-named commands. It carries commands and state only. Audio, waveforms and render products never cross it; they go through files or shared memory (ADR-0003). How the renderer reaches the protocol is an open question of ADR-0003.
8. For either candidate, the browser engine ships with the app at a version we pin. It never updates itself under the app. We decide when to upgrade, and we switch only after the automated tests pass. The pin is checked at run time:
   - Tauri sets `webviewInstallMode` to `fixedRuntime` explicitly.
   - The guardian, which starts the UI process (ADR-0002), sets `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` to the bundled runtime in `app/<version>/webview2` and removes every other `WEBVIEW2_*` variable from the UI process environment.
   - At startup the shell logs the engine version it actually loaded and the user data folder it actually uses, and it reads and logs the WebView2 policy values under HKLM and HKCU. It fails with a coded error (ADR-0013) if the version is not the bundled version, if the user data folder is not the per-major folder of the next bullet, if a policy value would change the runtime folder, the user data folder or the browser arguments, or if the bundled folder is missing. It never falls back to an installed evergreen runtime.
   - Each runtime major gets its own user data folder under `webview/` in the app root (ADR-0014), so that a rollback to the previous version starts cleanly.
   - No self-updater is used in any form, including `tauri-plugin-updater`, Electron's `autoUpdater` and `electron-updater` (ADR-0019). A new runtime reaches users only through the guardian's update path (ADR-0018).

Pending the bake-off:

9. The shell is chosen from two candidates after both are prototyped. The comparison as of 2026-12:

| | Tauri 2 + Fixed Version WebView2 | Electron (bundled Chromium) |
| --- | --- | --- |
| Version pinning | Possible: runtime in the versioned program folder (`app/<version>/webview2`); Edge ships a new major every 2 weeks; only the latest two majors are promised to stay downloadable, so we archive every runtime we ship (ADR-0019); environment variables and policy values can redirect the pin, so item 8 removes and checks them | Pinned by design; 8-week majors and only the latest 3 supported, so we must follow upgrades; security fixes are backports to an older Chromium (inferred) |
| Size on Windows | About +180 MB in the installer (Tauri); over 250 MB unpacked (Microsoft) | 158.65 MB zip, 375.1 MB unpacked (45.6.1, x64) |
| Process failure handling | No ready hook in Tauri; must reach the WebView2 native API through `with_webview` | Built-in events; built-in crashpad with a configurable dump folder |
| Community Mac port | Tauri switches to the system WKWebView (WebKitGTK on Linux), whose version cannot be pinned; IME confirming Enter most likely still out of order; behaviour differs from Windows. Under item 14, a Mac port would use another shell | Same bundled engine, same behaviour |
| Portable | Possible; needs an ACL grant on Windows 10 and, from runtime 159, on Windows 11; cannot run from a network path | Possible as an unpacked folder; its own "portable" format unpacks to the temporary directory and is not used |
| Windows 10 support horizon | Runtime updates on Windows 10 22H2 until at least October 2028 | Not checked |
| History | Used by UtaiSynthesizer (v2) | Used by UTAI (v1); unexplained compositor black screen on record (unverified) |

For both candidates, security updates of the bundled runtime follow ADR-0018 item 27.

10. The winner must meet these conditions, taken from the comparison:
    - Tauri: the Fixed Version runtime ships inside the versioned program folder (`app/<version>/webview2`), never the evergreen runtime, and `webviewInstallMode` is `fixedRuntime`. The WebView user data folders are under `webview/` in the app root (ADR-0014), one per runtime major (item 8). Process-failure handlers are registered on the WebView2 native API through `with_webview`. The runtime folder needs an RX grant to `*S-1-15-2-2` and `*S-1-15-2-1`. The guardian verifies the grant at every start and applies it when it is missing, for example after the app root was unzipped or copied. The installer, the guardian's update path and any repair step apply and verify it as well. This applies on Windows 10 and, from runtime 159, on Windows 11.
    - Electron: it ships as an unpacked folder, never as the electron-builder portable format; its user data paths point into the app root, one folder per runtime major (item 8); lost renderer and child processes are handled.
11. Bake-off gates. Each gate is judged by a machine check, not by impression:
    1. Lyric entry in the piano roll with a Japanese IME and a Chinese IME. An Enter that confirms a composition must not commit the lyric.
    2. 5000 notes with dense pitch curves scroll and zoom at 60 fps on an integrated GPU.
    3. Killing the renderer process of a popped-out window recovers that window without data loss, and the main window and other pop-outs keep running without a reload.
    4. Relocation: copy the whole app root to another drive and start it there, on clean Windows 10 22H2 and Windows 11 virtual machines with runtime 159 or later, once under an ASCII parent folder and once under a non-ASCII parent folder. The guardian, the shell and the bundled runtime must start from the moved folder. Under the non-ASCII parent, the data-root rule of ADR-0014 item 8 must be shown, and the app must run once the data root is on an ASCII path. One more run places the app root on a FAT or exFAT volume (ADR-0014, Consequences). Such a volume cannot hold the data root, so the data-root rule of ADR-0014 item 8 must be shown there (ADR-0014 item 3). Whether the bundled runtime can start from such a volume at all is untested (see Risks); if it cannot, the run records the coded error (ADR-0013) and whether the rule was shown, and how the rule is shown in that case is open (see Open questions). Once the data root is on an ASCII path on NTFS, the guardian, the shell and the bundled runtime either start from that program folder or the start fails with a coded error (ADR-0013); which of the two holds is untested (see Risks). The result is recorded.
    5. Han characters in lyrics use the glyph forms of each note's language (Japanese forms for Japanese lyrics, Chinese forms for Chinese lyrics), in the DOM and on the canvas.
    6. A data-only theme file applies to both the DOM and the canvas (ADR-0016).
    7. Electron only: re-test the recorded compositor black screen on current hardware of the affected GPU generation.
    8. Update drill: through the guardian's A/B update path (ADR-0018), swap the runtime (WebView2 158 to 159; Electron 45.6.1 to the next 45.x), rerun the automated UI smoke test and record how long the whole cycle takes.
    9. Pin proof: start with a foreign `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER`, a `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` value and an HKCU WebView2 policy value. The app must still load the bundled version with its own user data folder and browser arguments, or refuse to start with a coded error.
    10. Rollback: after a run on runtime N, roll back to N-1. The app must start, and settings must come from `config/`, not from web storage.
    11. UI silence: during the whole end-to-end suite, no render audio session belongs to the UI process tree (checked by session enumeration; on Windows 11 also by process loopback capture, which needs build 20348 or later). IsDocumentPlayingAudio (WebView2) or isCurrentlyAudible (Electron) never becomes true. Before the suite, a tone played in a muted test window checks that the engine reports the audible state under the mute at all (documented for WebView2, unverified for Electron). Pressing unhandled Alt+letter combinations produces no system beep.
    12. Clock record round trip: the clock record (ADR-0003, ADR-0008) reaches every window, by shared buffer or binary message, and the error between the displayed and the audible playhead is measured.
    13. Job containment: on each candidate, the shell's whole process tree (the WebView2 browser process and its sandboxed children, or Electron's helper processes, and the crash handler) runs inside the guardian's kill-on-close Job without breakaway (ADR-0002 item 3). Killing the guardian leaves none of these processes running, and a crash injected into a web-engine process still writes a crash dump.

11a. A candidate that fails a gate of item 11 is not chosen. The choice is recorded in a new ADR and reported to the owner, who may overrule it (owner decision, 2026-12-08). (settled on 2026-12-08)

11b. If both candidates pass every gate, the project lead lists the advantages and disadvantages of each and chooses by weighing them; the owner also tries both prototypes (owner decision, 2026-12-08). The list covers at least the points named when the owner was asked: whether one shell can serve both Windows and a macOS port (item 14), the size of the installer on Windows, how long the shell can be supported on Windows 10, the burden of shipping the security updates of its web engine (item 9), and how the custom title bar behaves in use (ADR-0016 item 9a). Each point that can be measured is measured, and no point decides on its own. If neither candidate passes every gate, nothing can be chosen under item 11a, and the failed gates are reported to the owner first.

Also settled now, whichever shell wins:

12. The UI makes no sound; all audio is native (ADR-0008). The shell enforces this for every window, including pop-outs:
    - Every webview is forced muted (WebView2 `put_IsMuted(TRUE)`; Electron `setAudioMuted(true)`).
    - Permission handlers deny microphone, camera and speaker-selection requests.
    - Every window page carries a Content Security Policy with `media-src 'none'`, `script-src 'self'` (no `blob:`, no `data:`), `worker-src 'self'` and `frame-src 'none'`.
    - The shell handles `WM_SYSCHAR` for consumed Alt shortcuts and never calls `MessageBeep` or `PlaySound`.
    - OS notifications are silent.
    - A change of "document playing audio" in any UI webview is logged and shown as the error `UI_AUDIO_EMITTED` (ADR-0013). WebView2 reports this state even while the webview is muted, so the guard works under the mute. Whether Electron reports it while the view is muted is unverified; gate 11 checks it.

    The lint rules and the runtime tripwire for UI code are listed in `docs/dev/ui-audio-lint.md` (ADR-0016).
13. The UI shows only our own bundled local content. No window loads a remote web page. Script plugins run in QuickJS, not in a webview (ADR-0006). Manuals are local files. The shell locks this in two ways:
    - Navigation blocking: a window cannot navigate to, or open, any page outside the bundled content.
    - The Content Security Policy of item 12 also sets `default-src 'self'`. No directive, `img-src`, `font-src`, `style-src` and `connect-src` included, lists a wildcard, an `http:` or `https:` scheme source, or a remote host. `connect-src` (and `img-src`, if tiles are drawn as images) allows only the bundled content, the endpoint that the shell IPC needs and the tile scheme of ADR-0003 item 7a.

    The exact policy string, including that IPC endpoint and the tile scheme, is fixed in the shell prototype (see Open questions). A CI check asserts these directives on every window page (`docs/dev/ui-audio-lint.md` rule 9). The security update policy for the bundled engine rests on this item (ADR-0018).

14. A macOS port does not use the system WKWebView (owner decision, 2026-12-07). It also uses a bundled web runtime whose version we pin, as item 8 requires on Windows, and runs the same web UI. The shell layer stays thin and replaceable: the UI is web code that reaches core through the protocol of ADR-0003. A macOS port can therefore use Electron even if Windows uses Tauri. The project recommends Electron for a macOS port.

## Consequences

Easier:

- A renderer crash, a reload or a shell restart costs no document data.
- A community Mac port can replace the shell without changing core (ADR-0002).
- Users can spread panels over several monitors and keep their own layouts.
- End-to-end tests can drive the real core without a window; shell tests only need to cover view behaviour.
- A web runtime cannot change under the app without notice: the loaded version is logged and checked at every start, and a foreign runtime stops the start with a coded error.

Harder:

- Every panel must rebuild itself from core state, and windows stay in sync only through core events.
- Interactive gestures cannot wait for a core round trip on every frame. v2 painted drag previews locally with the same integer maths as the commit and committed once on release; a similar pattern is expected here (inferred, to be confirmed in the prototype).
- Keyboard focus and undo scope span several windows. Commands go to the focused pane (ADR-0007).
- Both candidates add a large runtime and make us ship its security updates (sizes and cadence above; policy in ADR-0018).
- The guardian must control the environment of the UI process, and the shell must check the loaded engine version and the WebView2 policy values at every start (item 8).
- Two prototypes cost time before feature work starts.

Risks and how we watch them:

- Whether each window really gets its own renderer process depends on the engine's process model; same-site pages may share a renderer. Gate 3 checks this on both candidates (unverified).
- Whether the browser engine's child processes and its crash handler work inside the guardian's kill-on-close Job without breakaway is not verified. Gate 13 tests it on both candidates before the process topology is fixed (ADR-0002).
- The Fixed Version ACL grant may not survive a copied folder (inferred). The guardian re-applies it at start (item 10), and gate 4 checks this on Windows 10 and Windows 11. Whether the grant can be applied, or is needed at all, on FAT and exFAT volumes is untested; gate 4 records the result.
- Fixed Version security builds for Windows 10 are guaranteed only until October 2028: Microsoft states updates on Windows 10 22H2 until at least that date. If Tauri wins, the Windows 10 floor must be reviewed before then. The Windows 10 horizon of Electron was not checked.
- Electron's security depends on how quickly its team backports fixes to an older Chromium (inferred).
- A macOS port may need a different shell from Windows (item 14), so shell-specific code must stay small.
- Whether Electron reports audible state while a webContents is muted is unverified. If it does not, the Electron half of the audio-state guard of item 12 can never fire. Gate 11 checks it with a tone in a muted test window.
- An unhandled Alt+letter key plays the default beep in Win32 windows; whether a WebView2 window under Tauri does this is unverified. System sounds may play outside the app's audio session, so session enumeration may miss them; gate 11 therefore also checks for the beep.
- Process loopback capture needs build 20348 or later, so on Windows 10 22H2 the UI-silence gate relies on session enumeration and the webview audio state alone.
- If Electron wins, the black screen must be explained or shown absent on current versions (gate 7).

## Alternatives considered

- **Tauri 2 with the evergreen WebView2 runtime (the v2 setup).** The runtime changes under the app and cannot be pinned. In v2 it broke export and preview on some files.
- **Tauri's default installer mode (`downloadBootstrapper`).** It installs the evergreen runtime.
- **A self-updater in the shell** (`tauri-plugin-updater`, which v2 shipped, or Electron's `autoUpdater`). Nothing may update itself (ADR-0019); updates go through the guardian (ADR-0018).
- **Same-heap popouts from the docking library** (dockview, FlexLayout or rc-dock through `window.open`, or Electron same-site child windows). No state sync is needed, but every panel dies with the main renderer.
- **Only a bottom dock with a maximise toggle (the v2 layout).** It does not meet the need for detachable windows and user-arranged layouts.
- **Native Rust toolkits.** egui with egui_dock drags tabs out into windows drawn inside the main canvas, not OS windows, and per-locale Han glyph selection is undocumented. iced 0.14 has in-window pane splits but no pop-out into OS windows. Slint has no docking widget or 2D canvas API that we found. Its royalty-free licence forbids distributing an app that exposes Slint APIs, which collides with plugin UI; its GPLv3 option would fit the GPL-3.0-or-later application code (ADR-0017), so the missing docking and canvas support is the deciding reason. The published gpui crate has been frozen at 0.2.2 since 2025-10. Xilem calls itself experimental.
- **Qt 6 through cxx-qt.** Mature IME and native floating docks (KDDockWidgets, GPL or commercial; the GPL option is likely open to us under ADR-0017, inferred), but cxx-qt is in early development, has no Rust bindings for QWidgets, and adds C++ and LGPL obligations.
- **Avalonia (.NET, the toolkit of OpenUtau).** Mature IME, MIT docking with native floating windows, and OpenUtau's detachable piano roll as a precedent. It adds a .NET runtime and a second language, against the goal of few external dependencies.
- **Choosing a shell now without prototypes.** Each candidate has one hard flaw, so the choice is left to the gates.
- **The system web view for a macOS port, as a documented exception.** Not chosen: its version cannot be pinned, and the owner ruled it out on 2026-12-07 (item 14).

## Open questions

- Which shell wins. Decided by the bake-off under items 11a and 11b.
- Which other panels (settings, component manager, plugin manager) can detach, and whether more than one editor can be docked at once.
- Whether and how components contribute UI is open in ADR-0004. Web UI from a component is not content we bundle, so if it is allowed, item 13 and the security update policy of ADR-0018 must be reviewed.
- The exact Content Security Policy of items 12 and 13 for the winning shell, including the endpoint its IPC needs and the tile scheme of ADR-0003 item 7a in `connect-src` (and in `img-src` if tiles are drawn as images). It is fixed in the shell prototype. Whether a shell exposes the tile scheme as an http(s) origin is unverified; the policy string depends on it.
- The title bar on macOS is open in ADR-0016; the Windows form is ADR-0016 item 9a.
- Whether the guardian also sets `WEBVIEW2_USER_DATA_FOLDER` and `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` itself, to the per-major user data folder and our own browser arguments, so that the WebView2 policy values for these settings are not consulted; and how the shell tells whether a policy value would change the runtime folder, the user data folder or the browser arguments (item 8). Whether the precedence stated in Context holds for each of the three settings, including when our own browser arguments are empty, is unverified, and no way to read the browser arguments actually in effect has been identified. The shell prototype settles this, and gate 9 checks the outcome.
- Whether the CEF (Chromium Embedded Framework) runtime of Tauri 3, once it leaves pre-release, lets one Tauri shell ship a pinned engine on both Windows and macOS. As of 2026-12-08 it exists only in pre-releases (tauri 3.0.0-alpha, tauri-runtime-cef 3.0.0-alpha). It is reviewed when a stable release exists (ADR-0019 item 2).
- How the data-root rule of ADR-0014 item 8 is shown when the bundled web runtime cannot start from the program folder (for example on a FAT or exFAT volume), for instance by the guardian's native window (ADR-0002 item 3), and whether that outcome fails gate 4 (item 11a).
- What the Electron shell checks at startup to show that it runs the bundled engine, beyond the checks of the loaded version, the user data folder and the bundled folder in item 8, and which variables the guardian removes from the UI process environment for Electron. Item 8 names the variables to remove and the policy values to read only for WebView2, and gate 9 uses only WebView2 values. The prototype phase measures which environment variables (for example `ELECTRON_*` and `NODE_OPTIONS`) and policy values change how Electron runs, and tries Electron fuses set at packaging time and a check by the guardian of the unpacked folder against a per-file hash list before it starts the shell, alone or together; which fuses are set, how much of the folder such a check covers, and what it adds to start time, are open.
- How gate 8 is judged for Electron, and whether item 11a counts the result as a failed gate, if no later 45.x release exists when the gate runs. Gate 8 names the swap from 45.6.1 to the next 45.x and does not cover this case. Candidates include recording the Electron half as not run, or deferring the choice of shell until the swap can run.
- Whether a gate 7 re-test that reproduces fully black frames, while the cause stays unexplained, fails gate 7 under item 11a. Gate 7 asks only for a re-test, while Risks states that if Electron wins, the black screen must be explained or shown absent on current versions.
- Which UI framework and build tool the web UI uses. No ADR records this choice, yet the rule set listed in ADR-0016 item 14 includes `react/forbid-elements`, rule 4 of `docs/dev/ui-audio-lint.md` applies eslint-plugin-react to TSX, and its rule 10 names a Vite build check. The prototype phase compares at least two candidates, React with Vite among them, on the same minimal test page. A choice under which `react/forbid-elements` cannot be kept changes a rule that ADR-0016 item 14 lists, which needs a new ADR (ADR-0021 item 15).
