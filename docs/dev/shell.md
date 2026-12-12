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
| `views.rs` | Opens the windows, wires the engine's events, and handles the messages |
| `log.rs` | Writes one JSON object per line to stderr; the engine adds lines of its own that are not JSON |

`docs/dev/protocol.md` describes the messages between a page and the shell.

## Start

The guardian starts the program from `app/<version>/`, next to `webview2/` (the unpacked Fixed Version runtime) and `ui/`
(a build of the UI), with these variables:

- `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` is that `webview2` folder. No other `WEBVIEW2_*` or `COREWEBVIEW2_*` variable may
  be set, because they win over the arguments of the program.
- `UTAI_APP_ROOT` is the app root. The engine's data goes to `webview/<major version>/` in it.

The checks run before any page is loaded, and their result is logged as `shell.pinCheck`:

| Exit code | Meaning |
| --- | --- |
| `0` | The main window was closed |
| `1` | No window could be opened, or the browser process ended (`SHELL_WINDOW_FAILED`) |
| `0x20550001` | Not the bundled engine: a variable, a policy, the version, the data folder, a module or the browser process differs (`SHELL_PIN_CHECK_FAILED`) |
| `0x20550002` | The bundled runtime is missing (`SHELL_RUNTIME_MISSING`) |

A renderer that ends is reloaded, at most `RESTART_MAX` times within `RESTART_WINDOW_SEC` for each window.

## What a page cannot do

It cannot call Tauri's commands (the shell declares no capability), open a window other than through `shell.openWindow`,
leave the UI's page, download a file, show a script dialog, or get a permission such as the microphone. Every window is
muted, and a page that plays sound anyway is reported as `UI_AUDIO_EMITTED`.

The first `fetch` after a blocked `window.open` fails once on runtime 158. The page's side of the hop repeats a batch
for this reason, and the shell handles a repeated batch once.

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

The tests find and read controls with Windows UI Automation. WebView2 158 answers it without any switch, and an
element's `id` is its automation id. No second program of the runtime's version is needed, and the shell has no test-only
channel.

- Invoking a control through UI Automation also works on a desktop that is not shown, so such a test does not disturb the
  person at the machine. It does not produce pointer or keyboard events.
- Tests of real pointer and keyboard input have to inject it with `SendInput`, which reaches the shown desktop only. They
  belong in a virtual machine. This part has not been tried yet.

Shell B is to use the same method; whether Electron answers in the same way is checked with that shell.
