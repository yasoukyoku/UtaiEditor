# Shell B (Electron)

`shell/electron` is the second shell candidate of ADR-0015. It shows the same build of the pages as shell A, speaks the
same protocol to core and writes the same log lines, and both shells are to pass one end-to-end suite. This file lists
what differs from shell A; everything that it does not mention is as `docs/dev/shell.md` describes it.

## Layout

| Folder | Task |
| --- | --- |
| `src/plain` | Everything that decides something: frames, messages, a connection, the link to core and the one to the guardian (`guardian.ts`), what the pipe module's answer gives a link (`pipeOpen.ts`), the relay between pages and core, the way of the clock records (`clockRelay.ts`), the pages of a window, the checks of the start and its steps, the order of the end, the log lines. It imports neither `electron` nor files nor child processes, so `node --test` runs all of it |
| `src/main` | The thin layer that uses Electron: `ending.ts` (imported first; the fault listeners, the log, the link to the guardian and the only function that ends main), `main.ts` (the start), `engine.ts` (switches, scheme, crash reporter, session handlers, the accessibility call), `native.ts` (the only file that loads native code: the pipe module, after its hash), `windows.ts`, `messages.ts` (messages of the pages, the link to core and the clock records) |
| `src/preload.ts` | Gives a page one object, `utaiShell`, with `send`, `receive` and `clock`, which `src/plain/pageShell.ts` makes; nothing else of Electron or Node |
| `scripts/pack.js` | The steps of the assembly that need Node: the archive with `native.json`, its integrity entry, the resources and the fuses |

The Node-API module of shell B is the Rust crate `crates/utai-pipe-node`, which Cargo builds as `utai_pipe_node.dll`.
The assembly puts it beside the archive as `resources/utai-pipe.node`, and `native.json` in the archive holds its
SHA-256. Main opens the pipes of core, of the guardian and of audio's clock through it: the module opens the pipe with
the checks of `utai_ipc::pipe` and gives the handle to the program's C runtime, and a `net.Socket` of that descriptor
does all reading and writing.

Lint keeps the split: an import of `electron` in `src/plain` is an error, and so are `fs`, `original-fs`,
`child_process`, `autoUpdater` and `setAudioMuted` with anything but `true` anywhere in `src`. Native code is an error
(`Shell lint native:`) in `src`, in the unit tests and in the pipe tests: `process.dlopen` (the rule refuses a `dlopen`
of any object), `createRequire`, also by a computed name, `require()` of a `.node` file, and the free `require` and
`module` of CommonJS, through which any file loads under any name (`module.require`, `require.call`, an alias), except
in the two loaders, `src/main/native.ts` and the pipe tests' `tests/pipes/native.ts`. Vite bundles `main.ts` and
`preload.ts` into one file each, `main.cjs` and `preload.cjs`; a sandboxed preload cannot load a second file, so the two
share types only. The package has only development dependencies; nothing from npm is shipped.

## Start

The guardian starts `app/<version>/electron/utai-ui.exe`, Electron renamed, whose `resources/app.asar` holds
`package.json`, `main.cjs`, `preload.cjs` and `native.json`, with the pipe module beside it as
`resources/utai-pipe.node`. `ui/` lies next to `electron/`, as for shell A. The variables are those of shell A; the
guardian still sets `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER`, which shell B does not read. The plan sets `stdout` to
`jsonLines` for this child (`docs/dev/guardian.md`).

- **Variables that move the engine** are removed by the guardian for every child and refused in a plan; shell B refuses
  to start if one is still there: `ELECTRON_*`, `NODE_*`, `CHROME_*`, `GOOGLE_*`, `BREAKPAD_DUMP_LOCATION`,
  `SSLKEYLOGFILE`, `SSL_CERT_FILE`, `SSL_CERT_DIR`, `OPENSSL_CONF`, `UV_THREADPOOL_SIZE` and `TZ`, compared without
  case.
- **Arguments**: exactly `--user-data-dir=webview/electron-45`, relative to the app root, which is the guardian's
  working folder for its children; the drill kit's plans give the same. Any other list is refused, because no fuse
  covers Chromium's switches (`--no-sandbox`, `--remote-debugging-port`, `--proxy-server`). So is
  `--force-renderer-accessibility`, with a value or without one: the shell turns on the pages' accessibility tree
  itself (see "Accessibility" below), and the switch would lock the engine's mode, so that a test would see a mode that
  users never have.
- **The pin**: the program is the engine, so there is no foreign runtime to load. `shell.pinCheck` compares Electron's
  version with the one that was built in, and the data folder with `<app root>/webview/electron-45`; `policies` is
  always empty and `shell.policies` says that this engine reads none. The pipe module is not part of the report: it is
  checked once the engine is ready, after the report, so a refused module shows `shell.pinCheck` with `ok: true`
  followed by `shell.refused` with `check: module`.
- Then the crash reporter (dumps in `webview/electron-45/Crashpad`, nothing uploaded), the switches that leave the
  engine without a network, `disable-features=CalculateNativeWinOcclusion` (logged as `shell.engineFeatures`),
  `disable-renderer-backgrounding` (see "The priority of a page" in [shell.md](shell.md#the-priority-of-a-page)), the
  sandbox for every renderer, the scheme of the pages and no application menu. The engine's native occlusion tracking
  takes a window that another one covers completely for a hidden one; with it, of two windows stacked exactly, the one
  whose renderer was lost first, close to the other's loss, reloaded a page that worked and talked to main, but UI
  Automation found only empty panes in it, the covered window and the one above alike. The main window opens once
  `index.html` could be read; the link to core and the one to audio's clock start after its `window.opened`. Except for
  its waits for the guardian and for the data folder, the shell sets no limit of its own to its start, whatever it takes.
- **The data folder** belongs to one main process at a time, and Electron's lock (`app.requestSingleInstanceLock`) says
  whose it is. The main process of the last run can hold it for seconds after its window has gone, longer on a busy
  machine, and the user can start the program again meanwhile. So before the engine starts the shell tries again
  (`src/plain/dataFolder.ts`), with a `shell.engineBusy` and its `attempt` for each try and the pauses of shell A: 200 ms,
  then twice as long each time, up to 1 s. After the 61st try, about a minute, it ends with code 1: a shell that ends has
  let the folder go long before, so this one runs on. A single try can take longer, because Chromium waits for the
  answer of a process that is there and does not get on. The guardian tries the start of the program four times, so while
  another one runs its report says for about four minutes that the window is still opening, and then that it could not be
  opened. It does not say that the program runs already.
- **The pipe module**: once the engine is ready, on every start, also one without a link, and before the pages are looked
  for, the shell reads `native.json` from the archive and `resources/utai-pipe.node` with `net.fetch`, as the engine
  reads the pages, and loads the module with `process.dlopen` only when its SHA-256 is the one in `native.json`; it must
  then have `connect` and `processStartTime`. Another hash, a `native.json` without one and a module that lacks a function
  are a pin refusal of the check `module`. A file that cannot be read, also because it is missing, and a module that does
  not load although its hash is right were not found wrong, so the shell ends with code 1 and another start may work. In
  both cases the detail names `resources/utai-pipe.node` and no path of the machine. A module that does not load is named
  only as `Error ERR_DLOPEN_FAILED`: the log keeps no text of the system, and Node gives no number. To see why, load the
  same file with `process.dlopen` in plain Node and run `tools/ci/check_crt_imports.py` on it. There is no other way to a
  pipe. The windows and the links are made only after the check, so nothing uses the module before it, and a refused
  module opens no window; the loss of a helper process is logged from before the engine is ready, during the check as
  well. The hello's `processStartTime` is the module's `processStartTime()`, the exact FILETIME, as shell A sends it.
- **The guardian**: the shell connects to it after the module's check, and waits for its answer before it looks for the
  pages (see "The guardian" below).
- **Accessibility**: once the guardian has answered, and before the first window opens, the shell turns on the engine's
  accessibility features `nativeAPIs` and `webContents` with `app.setAccessibilitySupportFeatures` and logs
  `shell.accessibility` with what the engine then has on (`src/plain/accessibility.ts`). Without the call the engine
  builds a page's tree only when the platform asks for it: a UI Automation property read (Name, AutomationId),
  TextPattern or IAccessible2 turns it on, Electron forces it for Narrator, NVDA, JAWS and ZoomText, and whoever answers
  the alert that the engine sends when a window is made turns on `nativeAPIs`. A client that makes only MSAA calls that
  do not turn it on (accName, accRole, accState, accLocation) may then find an empty document. With the call every page
  has its tree from the first query, and the platform's upgrades stay allowed, so a screen reader still gets the rest of
  the mode when it asks. A switch of Chromium with a value would lock the mode instead and is not used. The shell starts
  in this mode, `auto`; Chromium's complete mode (`app.setAccessibilitySupportEnabled(true)`, four features) and no call
  at all are the two other modes, which no setting chooses yet. Measured on one machine with Electron 45.6.1 (a page
  that changed a clock text every frame and 32 meter values ten times a second, no UI Automation client): no
  measurable CPU and about 2.5 MiB more private memory in all (about 4 MiB in the renderer); the complete mode cost
  about 12.6 MiB. A program on that machine had answered the engine's alert, so `nativeAPIs` was on without the call
  and this is the cost of `webContents` over it; the cost over a machine where nothing answers was not measured.

| Exit code | Meaning | Last lines |
| --- | --- | --- |
| `0` | The main window was closed, or the user logged off | `link.stats`, `core.closed`, `window.closed`; after `core.linkFailed` only `window.closed`; no `window.closed` when the user logged off |
| `1` | `SHELL_WINDOW_FAILED`: the main window, the pages, a data folder that another shell keeps, a preload of the main window that throws, a pipe module that cannot be read or loaded, the link to the guardian | `shell.failed`, `link.stats` |
| `1` | An error or rejection that nothing caught, also in the handler of the pages' messages | `shell.panic` with `message` and `location`, `link.stats` |
| `0x20550001` | `SHELL_PIN_CHECK_FAILED`: a variable, an argument, the version, the data folder or the pipe module (check `module`) | `shell.refused` |
| `9` | Node refused a variable before our script ran | stderr only |
| a status code | A missing library, a changed archive (`0x80000003`), a GPU that fails in every mode, a crash | stderr, and a dump after a crash |

`link.stats` stands there only if a connection was up. A missing program is the guardian's `PROC_START_FAILED`, so
`0x20550002` never occurs. Exit code 1 after an uncaught error is shell B's own: shell A's panic hook sets none.

## The guardian

The section "Guardian" of `docs/dev/shell.md` holds, with the same messages, times and exit codes, and with these
differences:

- The link needs the pipe module, so the shell connects only after the module's check. What it reports before, its pin
  check and the loss of a helper process, waits and goes out first. A start that ends before the link is up tells the
  guardian nothing but its exit code: so it is with every refusal of a variable, an argument, the version, the data folder
  or the module. Shell B therefore never sends `shell.refused`.
- The heartbeats come from `setInterval` of main, whose thread serves the windows. Node's timers and Electron's windows
  share that thread, so a heartbeat says that both run.
- When the user closes the main window, the goodbye goes out at its event `close`, and the process ends at `closed`. That
  one waits for the GPU process.
- At the end the last words are the last step, after the lines of the log and the link to core, and the process ends
  once they have left, or after 1 s. That limit does not use the code of the link, so a fault in it cannot keep the
  process alive either.
- When the user logs off, the shell ends at the event `session-end` of a window. Windows may end the process right after
  that event, so the goodbye is written before it returns. Only when an earlier message, such as a heartbeat, is still on
  its way at that moment does the goodbye wait for it, and then it can be lost. Before the first window is made there is
  no such event, so a start that a logoff ends then says no goodbye.

## The log

Shell B writes each line to stdout, and the guardian writes it into `<instance>.<run8>.<n>.jsonl`, so the file is the
same as for the other processes. A write to a pipe returns on Windows when it is done, so every line written before the
end arrives; the price is that main waits when the guardian does not read.

- `tid` is 0: Node knows no id of its thread.
- `shell.engineFeatures` (info) is shell B's own: it follows `shell.pinCheck` and lists in `disabled` the features of
  the engine that the shell turns off, today `CalculateNativeWinOcclusion`.
- `shell.accessibility` (info) is shell B's own too: it comes once, after the pipe module's check and before the first
  window, and lists in `features` the accessibility features that the engine has on after the shell's call, in
  Electron's names: `nativeAPIs` and `webContents`, and more if the platform has already asked for them. The first lines
  of a start without a link to core are therefore `shell.policies`, `shell.pinCheck`, `shell.engineFeatures`,
  `shell.engineMade`, `shell.accessibility`, `core.disabled` and `window.opened`.
- `shell.policies`, `shell.panic`, `shell.engineBusy` and `core.linkFailed` have sentences of their own. Eighteen of
  shell A's events do not occur here: `clock.buffer`, `clock.posted`, `clock.bufferFailed`, `clock.copied`,
  `shell.logNotOpened`, `shell.reentered`, `shell.notPosted`, `shell.engineSlow`, `shell.engineNotEnded`,
  `page.batchesLost`, `relay.missing`, `relay.reentered`, `core.linkNotStarted`, `window.notClosed`, `crash.capture`,
  `crash.channelFailed`, `crash.panicDump` and `page.fileNotRead`. The first four belong to the buffer that shell A
  shares with its pages. Electron itself closes a window whose page calls `window.close()`. It also sets no
  limit to the start of its engine, so there is nothing to try again. The three `crash.*` events belong to the crash
  client of our Rust programs, which this shell does not have; Electron has a crash reporter of its own.
- The steps of the start are those of shell A. `shell.engineMade` comes when Electron says that it is ready, which is
  after `shell.pinCheck`, because the pin needs no running engine. The step `window` therefore holds the check of the pipe
  module, the connection to the guardian and the look for the pages.
- `core.linkFailed` (error) says that the link's own code threw: the connection, its frames and messages, and the
  link, run from the stream's events, the callbacks of its writes, its timers, each attempt with the pipe module's open,
  and the calls with which the relay sends to core. Besides `message` it has `location`, the file, line and column
  of the first frame of the stack that is not Node's or Electron's own (for an error of a built-in such as `JSON.parse`,
  the line that called it), or null when what was thrown is no Error or its stack names no such frame. Shell A logs
  `shell.panic` with the location in the same case, before its
  `core.linkFailed`; shell B cannot, because `shell.panic` means exit code 1 here. What follows is as in shell A: the
  link stays down and makes no further attempt, requests at core are answered with "the shell's link to core failed",
  and every message for core ends with "not sent: the shell's link to core failed", at once from then on. The windows
  stay open. The `link.stats` of a connection that was up stands at the fault, before `core.linkFailed`; when the main
  window is closed, the shell ends with exit code 0 and `window.closed` as its last line, with no `link.stats` or
  `core.closed` after it. An error thrown by what the link calls, the relay's handler (and the windows behind it) or
  the log, is not one of the link: it ends the shell with `shell.panic` and exit code 1.
- `core.connected` gives in `peer.pid` the pid of the pipe's server, which the pipe module reads from the handle, as
  shell A does; `link.stats` gives in `peerPid` the pid that core's hello claims, as shell A and the other processes do.
  The two are not compared.
- In `link.stats`, `inboundWaits` and `panickedThreads` are always 0. `core.lost` has one more field, `longestDelayMs`,
  the greatest lateness of a 250 ms timer during the connection, which tells a blocked shell from an ended core.
  `window.closed` has one more field, `features`, the accessibility features read at the close, so that a user's log
  shows the mode they had, the platform's upgrades included.
- `shell.rendererGone` of a helper process has an empty `windowId` and no `pid`, and carries `serviceName` and `name`
  when Electron gives them as texts that are not empty; shell A sets neither.
- Texts from outside are cut after 2048 characters; a line over 256 KiB keeps its event and code and only says how much
  it lost (`{"cutBytes": n}`).

## Core and the pages

The rules of `docs/dev/shell.md` ("Core") and of `docs/dev/protocol.md` ("Relays") hold, with these differences:

- There are no batches. A page's message goes to main with `ipcRenderer.invoke`, and main answers once it has handled
  it. At most 16 messages of a page are on their way; the rest wait in the page's own process (`src/plain/outbox.ts`),
  and a message whose request was withdrawn while it waited is not sent. Without this brake a page that sent 200000
  messages of 1 KB made a second window wait up to 6.3 s and main grow by 587 MiB; with it, 29 ms and 55 MiB.
- Each message for core has its own wait of at most 100 ms for room in the connection's queue, in four steps of 25 ms,
  so that a busy stretch of main uses up one step and not the whole wait. Of core's messages at most 64 are handled in
  one turn, the rest after `setImmediate`, so that the windows are served in between.
- One thread does all of it: core's messages are decoded where the windows are served.
- When a write to core fails, Node closes the socket, so the last messages of an ending core can be missing; a request
  then ends with "it may have been carried out".
- A message can still wait for room when the connection ends, and then waits for the next link in its place. In shell A
  the main thread waits for the room, so a message has either gone or been refused before the next one comes.

## Clock

The section "Clock" of `docs/dev/shell.md` holds for the connection and its three events, but main does the work of the
thread, and no buffer is shared: this engine offers none that a page can only read.

- Main sends each record to every window at once, as an `ArrayBuffer` of its 128 bytes on the channel `utai-clock`, and
  the newest one again every 50 ms as long as the connection stands (ADR-0003 item 7b). So a new page soon has a record,
  and a page that hears nothing for longer than that can tell that audio has ended or main is blocked. An audio that
  stands still while its pipe stays open does not show in this way either, because the repeats are main's own copy: the
  page gets the same record again and again, and only its fields, such as `publisherTick`, tell that it is no new one.
  The records keep audio's numbers.
- In the page `utaiShell.clock` gives each of them to every receiver that was added, also when another one throws.
- A window whose renderer or contents are gone gets nothing. When Electron refuses a record for another reason, one
  `page.notReached` says so until a record has reached the window again.
- Nothing limits what waits for a page whose script hangs. At a hundred records a second its process grew by about
  0.1 MiB a second, and the page got all of them at once when it answered again. Main does not grow.
- What the relay itself throws ends the shell, as any other fault of main does; only the link to core has a guard
  against faults of its own code. In shell A such a fault ends the thread of the clock, and the windows stay.

## What a page cannot do

The same as in shell A, by Electron's means: navigations other than to our pages and redirects are cancelled
(`window.navigationBlocked`), `window.open` is denied (`window.popupBlocked`), permissions are denied
(`window.permissionDenied`, whose `kind` uses Electron's names), downloads are cancelled, `beforeunload` cannot keep a
window open, and every window is muted (`UI_AUDIO_EMITTED` if a page plays sound anyway). The engine has no network:
`host-resolver-rules` maps every name to `^NOTFOUND`, no proxy is used, and every window's WebRTC policy is
`disable_non_proxied_udp`, because the two switches do not cover UDP. `app.enableSandbox()` sandboxes a window even if
it forgets to ask. When the GPU process ends, the page goes on.

## The files of a page

Main answers the request of a page for a file with the response of `net.fetch` itself (`serve` in
`src/plain/files.ts`). It only puts our headers in place of all that the engine's file loader has set. The body stays
the stream that it was: main neither reads it nor makes a new `Response` of it.

That is a way round a fault of Electron, and not a matter of style. `protocol.handle` passes the bytes of an untouched
response of `net.fetch` on in native code. Those of any other response go through JavaScript, and a thread of the engine
copies them out of the buffers there, although nothing keeps these for it once the process ends. If the shell ends while
that thread still has something to copy, it crashes with `0xC0000005` after its last line, whatever its exit code was to
be ([electron/electron#55988](https://github.com/electron/electron/issues/55988), closed without a fix). The guardian
takes that for a crash, also after the user has closed the main window, and then it ends the engine's processes at once
instead of waiting for them.

The files need not be large for that; the thread only has to wait for its turn. With files of the interface's sizes and the
whole shell on one processor, 34 of 187 ends during a load were such crashes, and none of 176 with the untouched
response. On all processors of the same machine none of 250 ends was one without it either, not with files of 32 MiB
nor beside four busy threads, so a test that does not make the thread wait shows nothing.

The way round costs memory. Of each load Electron keeps a part in main until V8 next collects garbage, and V8 does not
count that memory, so nothing makes it hurry. It was about 3 MiB of a file of 32 MiB and all of one of 300 KB. For the
files of the interface, about 300 KB together, that is little. A page that loaded large files again and again without a
pause made main grow to more than 3 GiB within ten seconds, so a page that needs large files often needs another way.

The way round can go once `NodeStreamLoader` of Electron (`shell/browser/net/node_stream_loader.cc`) copies the bytes
before it hands them to the thread, or keeps them until the thread is done.

CI does not run `tools/dev/electron_windows.py`, so run it after an update of Electron. With `--only ends_while_loading` it
tells whether the way round still holds and whether it is still needed. It counts the bodies of which Electron makes a
stream of Node, which it does for all but those that it passes on itself: none with our answers, and each one if main makes
a new `Response`. It ends the shell on one processor during a load, twelve times, and compares the exit code with the one
that the shell meant. And with a new `Response` such an end must crash within 30 attempts; about every third one does. If
that case alone fails, Electron may have mended the fault.

## A window without its page

The section of the same name in `docs/dev/shell.md` holds, with these differences:

- Electron makes a window at once, so only the load of a page has a limit. A window can be closed while another one opens.
- The engine calls an empty answer with an HTTP status a loaded page, so the shell reads the status of each load. The
  `error` of `page.notLoaded` is that status, or the name and the number of the network error.
- A load that is broken off is no failure, because another one follows it. Electron reports it as a failed one, with the
  code -3 and mostly without a name, so the shell looks at the code. It happens when a page stops its load and loads
  itself again, and when a window loses its renderer while its page is on its way: the shell then loads the page again,
  but the first load may go on in a new renderer until the second one breaks it off.
- A preload that throws is no page either. In the main window it ends the shell with `1`; another window is lost at once,
  because the next load would meet the same script.
- The browser process is the shell itself. When it ends, the guardian starts the shell again.

## The windows that were open

The section of the same name in `docs/dev/shell.md` holds. `windows.ts` reads the places and applies them, and
`src/plain/places.ts` decides what fits into a message and whether a place is on a screen.

- Electron counts places in units of the display's scale, and the shell converts them to pixels and back. At a scale that
  is no whole number a window can come back a pixel beside its old place.
- Electron does not say of a window in the taskbar whether it goes back to filling the screen, so the shell takes what it
  saw last.

## Which window is in front

The section of the same name in `docs/dev/shell.md` holds, by Electron's means: `show()` puts the first window in front as
`SetForegroundWindow` does, and `showInactive()` brings back a window without the keyboard. Only a window that filled the
screen comes back otherwise: `maximize()` is the one way to that, and it makes the window active, although Electron's
documentation says that it does not. Such a window comes to the front if Windows lets it. It does not while the user works
in another program, but it may if there was no input for longer than its foreground lock time-out, or if no window at all is
in front at that moment (Microsoft's page of `SetForegroundWindow` has the conditions).

## Assembly

`tools/dev/electron_package.py` assembles the program from Electron's release archive, whose SHA-256 the installed npm
package names; nothing is downloaded, and the same input gives the same bytes. It renames `electron.exe`, writes the
icon, the names and the version, copies the module of `--module` (Cargo's `utai_pipe_node.dll`) to
`resources/utai-pipe.node`, puts our scripts and `native.json`, the module's SHA-256 as `{"utai-pipe.node": "<hex>"}`,
into `resources/app.asar` with its integrity entry, leaves out `electron_wer.dll` (it would leave a value in the user's
registry), and sets the fuses last, reading them back. Before it looks at the archive it refuses a module that is
missing or is not a Windows DLL for x64 (another DLL of that form is refused at the start, which finds our functions
missing), and `scripts/pack.js` refuses a folder without the module. The fuses:

| Fuse | Value |
| --- | --- |
| `RunAsNode`, `EnableNodeOptionsEnvironmentVariable`, `EnableNodeCliInspectArguments` | off |
| `EnableEmbeddedAsarIntegrityValidation`, `OnlyLoadAppFromAsar` | on |
| `GrantFileProtocolExtraPrivileges`, `EnableCookieEncryption`, `LoadBrowserProcessSpecificV8Snapshot` | off |
| `WasmTrapHandlers` | on |

Fuses and the integrity entry are bytes in the program, so whoever can write the folder can undo them; the program's
signature is gone too. Only the app's own list of hashes can tell damage.

## Running it

Build the guardian and core as for shell A, the module with `cargo build --locked -p utai-pipe-node`, and the pages with
`tools/ci/run_ui.py`, bundle the scripts and assemble the program with `--module TARGET/debug/utai_pipe_node.dll` (or
the release build's) from the work copy of `tools/ci/run_shell_electron.py` as `docs/dev/building.md` ("Shell B
(Electron)") describes, and lay it into an app root:

```sh
python tools/dev/app_root.py --shell electron --out ROOT --programs TARGET/release --runtime ASSEMBLED --ui WORK/dist
```

Then start everything with `ROOT/UtaiEditor.exe`.

For the [drill kit](drill-kit.md), assemble ROOT with diagnostic guardian, core and audio in PROGRAMS and the
slice page in place of the ordinary pages. FILE is the separate debug audio build with `diag,leak-samples`.
The held and stacked cases need `stand-in-core.exe` beside the kit, outside ROOT.

```sh
python tools/dev/app_root.py --shell electron --out ROOT --programs PROGRAMS --runtime ASSEMBLED --ui WORK/slice-page
slice-e2e run --shell electron --app-root ROOT --leak-audio FILE
slice-e2e engine --shell electron --case browser --app-root ROOT
slice-e2e engine --shell electron --case renderer --app-root ROOT
slice-e2e engine --shell electron --case renderer-crash --app-root ROOT
slice-e2e engine --shell electron --case held-reload --app-root ROOT
slice-e2e engine --shell electron --case held-close --app-root ROOT
slice-e2e engine --shell electron --case stacked-reload --app-root ROOT
```

The case `silence` needs another page in ROOT (see "Tone in a muted window" in [drill-kit.md](drill-kit.md)).

`stacked-reload` lays w2 exactly over main and ends the renderers of both windows close together. It re-checks on every
Electron upgrade the engine's defect that `disable-features=CalculateNativeWinOcclusion` avoids (see "Start"): of two
windows stacked exactly, the one whose renderer is lost first, close to the other's loss, reloads without a UI
Automation tree. Run it on a machine whose display scale is 100 %: at another scale the placement can pass without an
exact cover, and the case then tests nothing (see "Stacked reload" in [drill-kit.md](drill-kit.md)).

`tools/ci/run_shell_electron.py --work WORK --programs TARGET/debug --electron ZIP` runs, as CI does, the package's
lint, lint controls, type check and unit tests, the pipe tests, the build of the two scripts, the assembly and the
refused starts below; `TARGET/debug` needs `stand-in-core.exe` and the module `utai_pipe_node.dll` besides the guardian
and core ([ci.md](ci.md)), and the assembly and the refused starts take the module from there.

The pipe tests (`tests/pipes`) run the link to core and the relay of `src/plain`, wired as `src/main/messages.ts` wires
them, over real pipes, in plain Node and with real time: with `stand-in-core` and its options, and with the real core
that the real guardian starts. In one of them the real guardian starts a program that has only the link to the guardian,
as its shell. They open each pipe through the module `utai_pipe_node.dll` of the same folder, which
`tests/pipes/native.ts` loads without a hash. In the copy of the package, `npm run test:pipes` runs them with the folder
of the programs in `UTAI_TEST_PROGRAMS`; without it each test fails at once.

Two scripts start the assembled program and need Windows. Both assemble it themselves, from the options of
`electron_package.py`, `--module` included, with a new folder `--work` in place of `--out`:

```sh
python tools/dev/electron_checks.py --electron ZIP --package PACKAGE --build BUILD --module TARGET/debug/utai_pipe_node.dll --work NEW
python tools/dev/electron_windows.py --electron ZIP --package PACKAGE --build BUILD --module TARGET/debug/utai_pipe_node.dll --work NEW --programs TARGET/debug
```

- `tools/dev/electron_checks.py` starts it in ways that it must refuse: variables, no arguments or wrong ones, another
  folder or version, an error while the scripts load, three fuses turned over, a changed archive and a folder in its
  place, a pipe module with one byte changed (check `module`; the program as assembled goes on to the pages that its
  folder lacks, with `SHELL_WINDOW_FAILED`). For most guards a second start without the guard shows the difference. It
  also reads all nine fuses from the program and compares them with a list of its own, and assembles the program a
  second time, which must give the same bytes. No start opens a window, the job that holds the starts keeps a crash from
  showing a dialog, and `run_shell_electron.py` runs it.
- `tools/dev/electron_windows.py` opens windows on a desktop of its own that is never shown, with pages of its own and
  `stand-in-core` as core (`--programs`), and reads in the log what the shell does: the first lines, the accessibility
  features at the start and at the main window's close, the pages' guards, a load that is broken off, the network,
  sound, lost renderers, a lost GPU process and the name of its service, two windows sharing core, a page that sends
  without a pause, the priority of a page that is not shown yet, a second shell, a logoff, faults (one of them in the
  link's own code, after which the windows stay), ends during a load (see "The files of a page") and the sandbox.

`tools/dev/electron_unmuted.py`, with the options of `electron_checks.py`, starts nothing. It assembles into NEW/electron
the shell whose windows are not muted, which one control of the drill kit needs (see "Without the mute" in
[drill-kit.md](drill-kit.md#without-the-mute)).

## What shell B cannot do

- The pipe module checks the pipe as shell A does: a pipe of another owner or with a lower label is refused, and its
  server can impersonate the shell only at identification level. A process of the same user at the same label still
  passes, as it does for shell A. `native.json` catches a wrong or damaged module, not someone who can write the
  program's folder: such a person can change the archive and the program as well.
- Main is the browser process. A crash there, or a GPU that fails in every mode, closes all windows, which come back
  only with the next start of the shell.
- It does not end as shell A does on a fault in a call with which the relay sends to core: here such a fault fails
  only the link, and the windows stay. In shell A those calls run on the main thread, outside the link thread's
  `catch_unwind`, so a panic there ends shell A.
- If `new net.Socket` throws after the pipe module has given a descriptor for core's pipe, the link fails and the
  descriptor stays open until the shell ends: the shell's code may not use `node:fs` (rule 6 of
  `docs/dev/ui-audio-lint.md`), and the module has no function that closes one. On the pipes of the guardian and of
  audio's clock the shell itself ends then. Only a fault inside Node itself can do this, or an answer of the module
  that carries a descriptor but has another shape, which would be a defect of the module.
- Its accessibility is the engine's basic tree from the start, with the platform's upgrades allowed (see "Start"), not
  the complete mode. That a client that makes only MSAA calls may find an empty document without the call, on a
  machine where nothing answers the engine's alert, and finds the page with it, is inferred from Chromium's design and
  still to be checked on such a machine: on the machine where it was tried, something answered the alert, and such a
  walk found the whole page also without the call (and turned on `webContents` by itself).
- With the occlusion tracking off, a window that another one covers completely, and that is not minimized, is no longer
  taken for a hidden one, so a page that draws every frame keeps drawing. A test app that drew a full-window canvas
  every frame cost, in two stacked windows, 19.4 % of one core with the switch and 12.2 % without it, about as much as
  in two windows side by side (17.2 %). A minimized window still stops drawing.
- Main does not know the window or the pid of a lost helper (it knows its service name, and its name when Electron gives
  one), or why a fail-fast end happened, since such an end leaves no dump.
