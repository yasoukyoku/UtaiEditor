# Shell A (Tauri and WebView2)

`shell/tauri` is one of the two shell candidates of ADR-0015. Its program, `utai-ui.exe`, is the shell's main process:
it owns the windows, checks that they run on the bundled web engine, and passes messages between the pages and core. It
keeps no document state. Core is not connected yet, so every message to it fails with `IPC_PEER_GONE`.

## Layout

| Module | Task |
| --- | --- |
| `pins.rs` | Judges the engine, the environment variables and the policies; holds the bundled version |
| `policies.rs` | Reads the six WebView2 policies that the loader honours, in HKLM and HKCU |
| `engine.rs` | Makes the WebView2 environment and reads what it says about itself |
| `pages.rs` | Serves the UI's files under `http://utai-ui.localhost`; decides which addresses a window may show |
| `hop.rs` | Takes the numbered batches of a page, answers malformed messages, and holds the list of methods a page may call |
| `views.rs` | Opens, closes and remakes the windows, and holds the shell's state |
| `wire.rs` | Sets up the engine for one window and handles its events: navigation, sound, failed processes |
| `relay.rs` | Handles the messages of the pages: answers those for the shell and passes on those for core |
| `log.rs` | Writes one JSON object per line to stderr; the engine adds lines of its own that are not JSON |

`docs/dev/protocol.md` describes the messages between a page and the shell.

## Start

The guardian starts the program from `app/<version>/`, next to `webview2/` (the unpacked Fixed Version runtime) and `ui/`
(a build of the UI), with these variables:

- `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` is that `webview2` folder. No other `WEBVIEW2_*` or `COREWEBVIEW2_*` variable may
  be set, because they win over the arguments of the program.
- `UTAI_APP_ROOT` is the app root. The engine's data goes to `webview/<major version>/` in it.

The values of the WebView2 policies are logged first, as `shell.policies`, whether or not they are refused. A start that is
refused before the engine runs (a policy, a variable, missing files) logs only `shell.refused` after that. Once the engine
runs, it is checked before any page is loaded, and the result is logged as `shell.pinCheck`:

| Exit code | Meaning |
| --- | --- |
| `0` | The main window was closed |
| `1` | The shell could not open a window, or could not keep its web engine running (`SHELL_WINDOW_FAILED`) |
| `0x20550001` | Not the bundled engine: a variable, a policy, the version, the data folder, a module or the browser process differs (`SHELL_PIN_CHECK_FAILED`) |
| `0x20550002` | The bundled runtime is missing (`SHELL_RUNTIME_MISSING`) |

## When a process of the engine ends

| Process | Answer of the shell |
| --- | --- |
| Renderer of a window | The window loads its page again, at most `RESTART_MAX` times within `RESTART_WINDOW_SEC`; after that it stays empty |
| Browser process | The shell makes a new engine, checks it, and opens every window again at its old place; within the same limits, after that it exits with `1` |
| Any of them while a window is being opened | The engine never reports the window, so the shell exits with `1`: at once if it was the browser process, otherwise when the step is over its time limit (`READINESS_TIMEOUT_MS` for the start, `HEARTBEAT_TIMEOUT_MS` for another window) |
| Another helper process | Nothing; the engine restarts it |

Each case is logged as `shell.rendererGone`. A page that is loaded again keeps the id, the kind and the parameters of its
window and nothing else.

## What a page cannot do

It cannot call Tauri's commands (the shell declares no capability), open a window other than through `shell.openWindow`,
leave the UI's page, download a file, show a script dialog, or get a permission such as the microphone. Every window is
muted, and a page that plays sound anyway is reported as `UI_AUDIO_EMITTED`.

The engine has no network: its arguments let no name and no address resolve and use no proxy. This matters on runtime 158
even for what the shell blocks. A blocked navigation still sends its request, and the first request that a page makes after
a blocked `window.open`, whatever its address, is not handed to the shell but sent to port 80 of this machine. Without a
network that request fails, so the page's side of the hop sends a failed batch again, and the shell handles a repeated batch
once.

## Running it

Build the program and the pages, unpack the runtime that ADR-0019 pins, and assemble an app root outside the repository:

```sh
cargo build --release -p utai-shell-tauri
python tools/ci/run_ui.py --work WORK
python tools/dev/app_root.py --out ROOT --program TARGET/release/utai-ui.exe --runtime RUNTIME --ui WORK/dist
```

`WORK/slice-page` in place of `WORK/dist` gives the slice test page (`ui/test-pages/slice`), which plays, stops, exports
and opens windows. Then start `ROOT/app/<version>/utai-ui.exe` with the two variables above. `shell/tauri/icons/icon.ico`
is a placeholder until the application icon is drawn.

## Driving the windows in tests

No automated test drives the windows yet. The unit tests cover the decisions (which engine, address, message or policy is
accepted); that the engine's events reach them was checked by hand on runtime 158, and the end-to-end tests of the first
slice will check it from then on.

Those tests will find and read controls with Windows UI Automation. WebView2 158 answers it without any switch, and an
element's `id` is its automation id. No second program of the runtime's version is needed, and the shell has no test-only
channel.

- Invoking a control through UI Automation also works on a desktop that is not shown, so such a test does not disturb the
  person at the machine. The page gets the events of a click (`pointerdown` to `click`, marked as trusted), but no movement,
  no real position and no key.
- Tests of real pointer and keyboard input have to inject it with `SendInput`, which reaches the shown desktop only. They
  belong in a virtual machine. This part has not been tried yet.

Shell B is to use the same method; whether Electron answers in the same way is checked with that shell.
