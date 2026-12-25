# Shell A (Tauri and WebView2)

`shell/tauri` is one of the two shell candidates of ADR-0015; `docs/dev/shell-electron.md` describes the other one,
shell B, by what it does differently. Shell A's program, `utai-ui.exe`, is the shell's main process: it owns the
windows, checks that they run on the bundled web engine, and passes messages between the pages and core. It keeps no
document state. It is a client of core's pipe (see "Core" below) and of the guardian's (see "Guardian").

## Layout

| Module | Task |
| --- | --- |
| `pins.rs` | Judges the engine, the arguments in effect and the environment variables; holds the bundled version |
| `policies.rs` | Reads the seven WebView2 policies that choose the runtime, the data folder or the browser arguments, in HKLM and HKCU, for the log |
| `engine.rs` | Sets the loader's variables, makes the WebView2 environment, and reads what it says about itself and the command line of its browser process; holds the browser arguments |
| `pages.rs` | Serves the UI's files under `http://utai-ui.localhost`; decides which addresses a window may show |
| `hop.rs` | Takes the numbered batches of a page, answers malformed messages, holds the lists of methods that go to core and come from it, and sends a page's message to core as its generated type |
| `views.rs` | Opens, closes and remakes the windows, and holds the shell's state |
| `steps.rs` | Does the work of the main thread that waits for the engine, one piece after the other, and gives up what the engine does not finish |
| `place.rs` | Reads where a window is and puts it there again; cuts the list of the windows to what fits into a message |
| `retry.rs` | Tries the first start of the web engine again when WebView2 gave it up or another engine holds the data folder |
| `wire.rs` | Sets up the engine for one window and handles its events: navigation, sound, failed processes |
| `relay.rs` | Handles the messages of the pages: answers those for the shell and passes on those for core; carries out what `core_relay.rs` decides |
| `core_relay.rs` | Decides what happens to the messages between the pages and core, without threads or windows: the link's state, the requests at core and those that wait for the link |
| `link.rs` | The connection to core, on a thread of its own: connects, says hello, checks the peer, hands core's messages to the main thread and connects again after a loss |
| `clock.rs` | Takes audio's clock records on a thread of its own and copies them into the buffer that the pages read; makes that buffer and gives it to each page |
| `clock/diag.rs` | Serves the two diagnostic methods of the clock test page |
| `guardian.rs` | The connection to the guardian: heartbeats from the main thread, what the shell reports about itself, and its last words |
| `start.rs` | Knows which step of the start is open, and logs the end of each |
| `log.rs` | Writes the shell's log file; describes every event and keeps the system's error texts out of it |
| `crash.rs` | Logs what the start of crash capture did, and every panic |

`docs/dev/protocol.md` describes the messages between a page and the shell.

## Start

The guardian starts the program from `app/<version>/`, next to `webview2/` (the unpacked Fixed Version runtime) and `ui/`
(a build of the UI), with these variables:

- `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` is that `webview2` folder. No other `WEBVIEW2_*` or `COREWEBVIEW2_*` variable may
  be set, because they win over the arguments of the program, and no `MSEDGE_*` or `EDGE_*` variable, because the runtime
  reads some of Edge's: `MSEDGE_DUMP_LOCATION` moves its crash dumps. The guardian removes them all.
- `UTAI_APP_ROOT` is the app root. The engine's data goes to `webview/<major version>/` in it.
- `UTAI_RUN_ID` is the run's id, 32 lowercase hexadecimal digits; the pipe to core is named after it. Without it, or
  with an invalid one, the shell still opens its windows, logs `core.disabled` with the reason, and every request for
  core ends at once with `IPC_PEER_GONE`.
- `UTAI_PIPE_CORE`, if it is set, must be the name made from `UTAI_RUN_ID`; otherwise the link is off in the same way.
- `UTAI_PIPE_GUARDIAN` says that the guardian started the shell. It must be the name made from `UTAI_RUN_ID`, and the
  guardian must answer there; otherwise the shell exits with `1`. Without it, in a run by hand, the shell has no guardian.
- `UTAI_LOG_DIR` is the folder of the log files, an absolute path.
- `UTAI_INSTANCE` names the shell in its hello and its log file (`shell` if it is not set). `UTAI_DIAG=1` passes the
  diagnostic methods of core on and serves those of the shell, in a build with the `diag` feature only.
- `UTAI_CRASH_SOCKET` names the guardian's dump server ([crash-capture.md](crash-capture.md)). The shell runs without it.

After it has checked these, the shell sets `WEBVIEW2_USER_DATA_FOLDER` and `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` in its
own process, to the values that it also passes to the loader. With a variable for each of the three settings, the loader
looks at no policy for them, so such a policy, set by somebody on the machine, neither changes them nor keeps the shell
from starting (ADR-0015 item 8a, which also gives the order in which the loader looks).

The first statement of `main` starts crash capture. A panic of any thread is logged as `shell.panic`, then asks for a
dump and logs `crash.panicDump`, and then the standard library reports it and unwinds. A text of Windows in it is taken
out first, also from that report ([crash-capture.md](crash-capture.md)).

The shell writes its own log, `<instance>.<run8>.<n>.jsonl`, in the line format of the other processes
(`crates/utai-log`), with an error's code in `code`. A later start in the same run begins above the highest index of
its chain ([guardian.md](guardian.md)). Without a log folder or a valid run id, or when the file cannot be
opened, it says so as `shell.logNotOpened` and writes its lines to stderr instead, as it does with a single line that
the file does not take (`logError`). The engine and the report of a panic write to stderr as well, and not in JSON; the
guardian keeps that stream in `<instance>.<run8>.stdio.<n>.log`. An error of the system is logged with its number and
its kind, never with its text, which is in the language of Windows.

The first event in the log file is `shell.policies`, with every value of the policies that `policies.rs` reads. They are
only logged. `affects` names the setting that a value is about if it names this program or every program, and `none`
otherwise. It is always `none` for the four policies that choose among installed runtimes (`ReleaseChannels`,
`ChannelSearchKind`, `ReleaseChannelPreference` and `DowngradeVersion`), and it does not say that a value has an effect.
If the policies cannot be read, the event is a warning with an empty list and the `reason`, and the start goes on. Then
comes `crash.capture`, with `crash.channelFailed` after it when the dump server is not there. A start that is refused
before the engine runs (a variable, missing files) logs only `shell.refused` after that. Once the engine runs, it is
checked before any page is loaded, and the result is logged as `shell.pinCheck`. This check reads the arguments in effect
from the command line of the browser process: the last occurrence of each switch of ours must have our value, and the
last `--disable-features` must name our features. The refusal names the switch and what stands there. A switch that is not
one of ours is not noticed, because the engine adds many of its own.

The log says how far a start came. Each step ends with an event, and while the start goes on these have the time since
the first line of the log, `sinceFirstLineMs`:

| Step | Ends with |
| --- | --- |
| `preparation` | Nothing: the engine is made next. What comes before it, the checks among it, has the times of its lines |
| `engine` | `shell.engineMade`: the environment of the web engine is there |
| `window` | `window.opened`: the main window is made, its engine has passed the check, and its page is on its way |
| `page` | `page.loaded`: the page of the main window has loaded |
| `show` | `window.shown`: the main window is on the screen, and the start is over |

`shell.failed` names the `step` that was open if the start was not over. An engine that is lost during the start is made
again, and then the steps from `engine` on come again. `page.loaded` and `window.shown` come only in the start;
`shell.engineMade` and `window.opened` come later too, without the time.

The shell sets no time limit to its start. WebView2 has one: when its browser process does not answer for about a minute,
it mostly starts a second one, and then it gives up with `0x800705B4` (`ERROR_TIMEOUT`), after 65 or 130 s in all, when it
makes the environment or the view of the window. On a slow disk that is no fault, and the next try finds more of the files
in memory. So the shell tries again, with a new environment each time, until the window opens or the shell is ended from
outside; the heartbeats go on meanwhile. Each try that WebView2 gave up is a `shell.engineSlow` with its number
(`attempt`), its time (`tookMs`) and the `error`, and has the time since the first line as well. The `engine` of
`window.opened` is the number of the try that opened it.

`0x800700AA` (`ERROR_BUSY`) comes within a second: two browser processes have ended before they answered. They do so while
another engine holds the data folder, mostly that of the last run, which holds it for some seconds after the end of the
program. The shell then tries again in the same way, with a `shell.engineBusy` for each try and a pause before the next
one: 200 ms, then twice as long each time, up to 1 s. `dataFolderHeld` says whether an engine holds the folder: it has
`EBWebView/lockfile` open as long as it runs. Such tries have two limits in a start, and at each the shell exits with `1`:

- The 61st with the folder held, more than a minute after the first. An engine that ends has let the folder go long
  before, so this one runs on. The `error` says that another web engine holds the data folder.
- The fourth with the folder free. The processes end for another reason then, and that is not one that passes.

Any other error ends the shell at once. So it is with a second start of the program on the same desktop while the first
one runs: WebView2 answers `0x8000FFFF`. On another desktop it answers `0x800700AA` as long as the first one runs (both
measured on 158). The guardian of the second start tries it four times, so on the same desktop its report says after a few
seconds that the window could not be opened. It does not say that the program runs already.

Nothing of a failed try stays. Its window is hidden and goes with it, and an answer that WebView2 gives after that opens
nothing. The shell also ends the browser processes that it has started, because WebView2 leaves them behind: one that
came up during the next try took that one's engine down, and WebView2 then reported `0x80080005` or nothing at all
(measured on 158). `shell.engineNotEnded` says that one of them could not be ended.

If the first page of the main window does not load, the shell exits with `1`, and the `error` has the HTTP status and the
error status of WebView2. A file of the UI that is there but cannot be read is 404 for the page, and `page.fileNotRead`
has the reason. A page of any other window, or a later one of the main window, that does not load is `page.notLoaded`,
and the window has [lost its page](#a-window-without-its-page).

| Exit code | Meaning |
| --- | --- |
| `0` | The main window was closed, or the user logged off |
| `1` | The shell could not open a window or load its first page, could not keep its web engine or the page of its main window running, lost the guardian, or could not read a fact that a check needs (`SHELL_WINDOW_FAILED`) |
| `0x20550001` | Not the bundled engine: a variable, the version, the data folder, a module, the browser process or one of its arguments differs (`SHELL_PIN_CHECK_FAILED`) |
| `0x20550002` | The bundled runtime is missing (`SHELL_RUNTIME_MISSING`) |

The last two are refusals: the shell has read a fact and it is wrong, so the next start would find the same. If a fact
cannot be read, because access to a file is denied or the browser process is gone, for example, nothing was found wrong,
and the exit code is `1`: another start may work.

## The priority of a page

The engine gives the renderer of a window that is not on the screen idle priority, and a window of ours is hidden until
its page has loaded. On a machine whose processors are all busy such a page waits, and the user sees nothing. So both
shells start the engine with `--disable-renderer-backgrounding`: the renderer then has normal priority from its first
moment. Loading the first page, from the first line of the log, with all processors busy with other programs, three to
five starts of each in turns:

| | Without the switch | With it |
| --- | --- | --- |
| Shell A | 3.9 to 5.4 s | 1.9 to 3.6 s |
| Shell B | 37 to 46 s | 1.6 to 3.2 s |

The price is that the renderer of a minimised window of shell B keeps normal priority too. In shell A it has that
without the switch as well. A minimised window of shell B draws nothing in either case. That of shell A goes on drawing in
both, because its engine is not told that the window is minimised.

## When a process of the engine ends

| Process | Answer of the shell |
| --- | --- |
| Renderer of a window | The window has [lost its page](#a-window-without-its-page) |
| Browser process | The shell makes a new engine, checks it, and opens every window again at its old place, at most `RESTART_MAX` times within `RESTART_WINDOW_SEC`; after that it exits with `1`. If the browser process ends after the engine has reported a window and before the check has read the process, the check cannot read it, and the shell exits with `1` too |
| Any of them while a window is being opened | In the first start WebView2 starts another browser process itself. Later the engine never reports the window. If the browser process has ended, the shell gives this window up at once and makes the others again; otherwise its time runs out (see below) |
| Another helper process | Nothing; the engine restarts it |

Each case is logged as `shell.rendererGone`.

## A window without its page

- A window that has lost its page, because its renderer ended or the page did not load, loads it again, at most
  `RESTART_MAX` times within `RESTART_WINDOW_SEC`. After that no window stays without a page: another window is closed,
  and for the main window the shell exits with `1`. A page that is loaded again keeps the id, the kind and the parameters
  of its window and nothing else.
- A window besides the main one has `READINESS_TIMEOUT_MS` to come from the engine, and then the same time for each load
  of its page. After that the shell gives up this window, and the others stay. WebView2 has its own limit for the step
  that makes a window, 65 or 130 s.
- The main window has no such limit, because the shell cannot do without it. While it has no page, or no engine, the
  shell sends no heartbeat ([below](#guardian)), so the user hears that the window does not respond, and a page that never
  comes back ends the shell as one that hangs.
- The page of the main window hears of each other window that is lost, because it did not come or lost its page for good,
  with one `shell.windowLost`: the id of the window and the error. If the main window has no page then, its next one hears
  it. A page that has asked for a window with `shell.openWindow` gets the error as the answer; only if that page is gone
  is it a `shell.windowLost`. The log has `window.lost` for each of them.

One window is opened after the other, in the order in which they were asked for, and the windows that are there go on
meanwhile. A window that the user closes while the engine makes another one disappears at once, but it goes only after
that: Tauri uses the same lock of the main thread to make a window and to let one go. With the main window the shell gives
up the one that the engine makes, and ends.

## The windows that were open

The guardian remembers for the next start of the shell which windows are open ([guardian.md](guardian.md)).

- As soon as the main window is on the screen, and then once a second with the heartbeat, the shell looks at its windows,
  and if something has changed it sends the whole list as `shell.windows`: the number, the kind, the parameters and the
  place of each, the main window first. The place of a window that fills the screen or is in the taskbar is the one to
  which it goes back, and `maximized` says whether it fills the screen. Nothing says that a window was in the taskbar, so
  it comes back open. Places are in pixels of the whole desktop and hold the frame of the window.
- At its start the shell asks with `shell.windowsBefore` which windows the shell before it had open, and waits for the
  answer. The main window comes up at its old place. Once it is on the screen the others follow, one after the other,
  each with its number, its kind and its parameters. A new window gets a number that no window of this run has had.
- A window whose place is on no screen any more comes up where a new one does.
- A window that does not come is lost, and the others come all the same.
- A list that is too large for one message goes without the parameters of the last windows, as many as it takes, and
  `window.paramsLeftOut` has their `count`. Such a window comes back without its parameters.
- If the guardian answers with an error, `guardian.notAnswered` has it, and only the main window opens.

## Which window is in front

- **The first main window of a run**, and that of a shell without a guardian, comes in front of all others and gets the
  keyboard: somebody has just started the program and waits for it. Windows lets a program do that only if the program in
  front has started it or hands it that right, and the shell is started by the guardian, which has no window. So the
  guardian hands its own right on when the shell asks for the windows of before
  ([guardian.md](guardian.md)), and the shell calls `SetForegroundWindow` (`src/front.rs`). If the user has done something
  else since the start, Windows refuses that, and the taskbar button flashes.
- **A window that comes back**, that is every one that the shell before had open, comes on the screen without the keyboard:
  the user may be typing in another program. Tauri can show a window only with commands of Windows that make it active, so
  while it does that, a hook of the thread (`WH_CBT`) refuses every activation.
- Any other window, which a page has asked for or which is made again on a new engine, gets the keyboard when it comes on the
  screen if a window of ours has it.
- No window gets the keyboard while it is hidden. Tauri gives it to the page of a new window unless it is told not to, and
  the hidden window would become the active one.

## Guardian

The shell connects to the guardian before its first check, so that the guardian hears of a refusal too. The link needs no
thread beside the two of its connection: a timer of the main thread, which owns the windows, serves it.

- The timer sends a heartbeat every second. It goes on while the engine or Windows runs the message loop, for example
  while the user moves a window. Windows gives a thread its timer only when no other message waits, so while messages of
  core or of a page pour in, each turn of the main thread that handles them sends the heartbeat if the last one is a
  second old. If the main thread hangs, no heartbeat comes.
- When the main window loses its page or its engine, one heartbeat with `busy` (`mainPageLost`) asks for
  `READINESS_TIMEOUT_MS`, and then none comes until the window has a page again. After 10 s the user hears that the window
  does not respond ([report-window.md](report-window.md)). The guardian ends the shell when both that time and its limit
  for a silence are over ([guardian.md](guardian.md)).
- `shell.ready` says once in the life of the process that the main window is on the screen, at `window.shown`.
- `shell.pinCheck` and `shell.rendererGone` tell what the lines of the same names say. `shell.refused` comes right before
  an exit with one of the two codes of a refusal.
- `shell.windows` and `shell.windowsBefore` are described above.
- The guardian tells a shell one thing that it has not asked for: why core stays off. The pages hear it
  ([protocol.md](protocol.md), "Relays").
- `session.done` is the goodbye, when the user closes the main window or logs off. The shell says it before the window
  goes, because Windows waits there for processes of the engine, and one that stands still would keep it back. The
  guardian ends core and audio as soon as it hears it, so the shell ends its links to them first, and it tells the
  guardian nothing more. An exit with `1` has no goodbye, unless the user had closed the window before, and neither has a
  logoff before the main window is made, because Tauri's last event does not come then.
- Before the process ends, whatever the reason, the shell waits until all of this is on the wire, but at most 1 s, so
  that neither a page that hangs nor a guardian that reads nothing keeps it alive.
- When the link breaks, the shell exits with `1`: nobody would look after it any more.

A message that could not be sent is `guardian.notSent`, with its method and the error.

## Core

The shell connects to core after its main window has passed the engine check, on a thread of its own (`link.rs`). It
says hello as `shell` and keeps a connection only when the peer says it is `core`. What a page sees of the link, while it
is up and while it is not, is described in `docs/dev/protocol.md` ("Relays"); every window shares the one connection.

- The main thread is the only one that sends on the connection: a page's messages, and the refusal of a request of core.
  The messages of one turn of the main thread (a batch of a page, or a batch from the link) share one wait of at most
  100 ms for room; once it is over, a message of that turn goes only if there is room at once. The link thread only
  takes what core sends and hands it to the main thread, one batch of at most 64 messages at a time, and hands over the
  next batch only when the last one has been handled, 1 ms later after a full one, so that the windows get their input.
- So when the main thread is away for long, core's messages wait in the connection's queue, then in the pipe, and core's
  own write limit (10 s) may end the connection. The connection's `link.stats` then shows `inboundWaits` above zero, which
  tells such a loss apart from a core that ended. Opening a window does not hold them up.
- After a loss the shell connects again, with pauses of 100, 250, 500 and then 1000 ms, or 5000 ms when the last attempt
  met a cause that the next one would meet too (another protocol version, a missing capability, a peer that is not core
  or is of another run, a pipe of another owner). The pauses start over after a connection that stayed up for 5 s.
- A window's page ends when the window starts to show another document, its renderer ends, the window closes, or the
  windows are remade after the engine was lost. From then on answers for it are dropped (`page.answerDropped`) instead
  of reaching the next page, what it left waiting for the link is given up (`page.heldDropped`) except a Stop or a Pause
  that no Play of the page follows, and notifications are counted as missed until the next page sends its first message,
  also across a remade window (`page.notificationsMissed`, and `window.closed`). `shell.coreLink`, `engine.status` and
  `transport.stateChanged` do not count, because the next page gets them at its start.
- When the main window is closed, or the shell ends itself because of a failure, the connection is closed at once. The
  link thread is not waited for, unless it is just closing the connection itself.
  A connection that ended by itself gets up to 1 s to write its last notice to core (a protocol error, say) before it
  is closed.
- A Stop or a Pause that core had not answered when the connection ended is kept for the next one, and so again if that
  one ends too. Its new wait of 5 s begins each time, but 10 s after the shell got it, it is not sent any more, because
  its page has told the user by then that it failed. If the page has ended, the user has heard nothing, so it is sent
  also later.
- The shell does not send `audition.keepAlive` yet, so an audition that a page starts ends after its keep-alive time.
  With the current core no audition starts at all: core answers `audition.start` with method-not-found.

| Event | When |
| --- | --- |
| `core.disabled` | At the start, when the variables give no link: the reason, and the value that was refused (`given`) |
| `core.linkNotStarted` | The link thread could not be started: the kind of error and its system number |
| `core.connected` | A connection is up: its generation, the attempts it took, and as `peer` the role, instance, build and protocol of its hello with, as `pid`, the process id of the pipe's server, read from the handle |
| `core.unreachable` | An attempt failed: at the first failure, when the cause changes (its code, its parameters, or whether the next attempt would meet it too), and otherwise at most every 10 s |
| `core.lost` | A connection ended: the reason, the requests that ended with it, whether a Stop or a Pause goes to the next core (`keptStop`), answers that found no request, and protocol errors |
| `core.closed` | The shell closed the connection because the user closed its main window: the connection's generation, or null if the shell had not yet taken the connection into use |
| `link.stats` | Once for each connection that reached Ready, after it was closed, however it ended, with the same fields as in guardian, core and audio (docs/dev/core.md): the peer's role and process id and what `Connection::link_report` says (the pipe hop's counts); and the connection's generation. A handshake that did not finish has none; nor has a connection that is open when a panic of the main thread ends the shell (`shell.panic`), which then has its line in core's log only. The line stands before the connection's `core.lost` or `core.closed`, and may stand before its `core.connected`. Neither `core.lost` nor `core.closed` follows when the link fails (`core.linkFailed`), when the shell ends itself because of a failure, or when the main window closes just as the connection ends. A peer that says it is not core has a line too, with its own role as `peer` and the generation that the next connection gets, so select the lines by `peer` as well as by generation |
| `core.linkFailed` | The link ended by a fault of its own code, in shell A a panic of its thread (shell B adds `location`; `docs/dev/shell-electron.md`): its `message`. The link stays down, and messages for core end at once from then on |
| `core.protocolError`, `core.notificationDropped`, `core.requestRefused` | A message of core that is not passed on |
| `core.clockDropped` | A clock record from core, which the shell does not take: logged once a run |
| `core.notSent` | A notification for core, or the refusal of a request of core, that could not be sent |
| `core.evicted` | A request given up because 1024 requests already waited for core: its method and its age |

## Clock

The pages follow the sound with audio's clock record ([protocol.md](protocol.md)). The thread `clock-link` takes the
records from the pipe of audio and copies each into a buffer of WebView2 that all windows of an engine share. The main
thread makes that buffer for the first page of an engine and gives it, for reading only, to each page at its first
message. It does nothing else for the clock.

- The shell numbers the records itself, and its numbers go on in the buffer of the next engine. The epoch stays audio's.
- The buffer belongs to all windows, so nothing happens to it when a window closes. When the browser process ends, the
  thread first of all stops writing to it, and keeps only the newest record. The buffer of the next engine begins with
  that record.
- A connection counts from its first good record on. One that opened may still wait for its turn, because audio serves
  one client at a time, and may be that of an audio that has nothing to say yet. It has no line in the log until that
  record comes, however long that takes.
- When a connection ends, the thread forgets the newest record and makes the one in the buffer unreadable. A page keeps
  the last record that it has read, whose age (`lastGoodAgeMs`) then grows, and a new page has none. An audio that
  stands still while its pipe stays open does not show.
- After a loss the thread connects again, with the pauses of the link to core. It is not waited for at the end of the
  shell, whatever it is doing. A panic (`shell.panic`) ends this thread only: the windows stay, but no page gets a new
  record in this run.
- The audio process does not serve the pipe yet, so a start has one `clock.unreachable` and nothing more.
- With the diagnostic methods the buffer has room for a second record, which the writer of a test keeps itself.

Two diagnostic methods compare this way of the records with others. `clock/diag.rs` is built with the `diag` feature only.

- `diag.clockMapping` gives the process that serves the pipe a handle to the memory of the buffer, for reading and
  writing. The answer has the `handle` as a decimal number, which counts in that process only, and its process id as
  `writerPid`. The shell does not tell the process; the tester does, and the process closes the handle. As long as no
  connection brings records the error is `IPC_PEER_GONE`; a call of Windows that fails is `IPC_CONNECTION_FAILED` with
  its number.
- `diag.clockChannel` takes the name of a Tauri channel that the page has made. A thread `clock-channel` for each such
  request sends the newest record at once, on each change and after 50 ms without one, always through the main thread
  and never two at a time, until the page ends. While no connection brings records it sends nothing.

| Event | When |
| --- | --- |
| `clock.connected` | The first good record of a connection came: the attempts since the last one that brought a record, and as `serverPid` the process id of the pipe's server |
| `clock.unreachable` | An attempt brought no record: the `cause`. Each cause (its code and system number) has one line until a record comes. A frame before the first good record that is none is a cause too |
| `clock.lost` | A connection that brought records ended: their number (`records`) and that of the frames that were none (`frameErrors`) |
| `clock.buffer` | The buffer of an engine was made: the number of the `engine` and the `size` in bytes |
| `clock.posted` | A page was given the buffer: its `view` and the `engine` |
| `clock.bufferFailed` | A page was not given the buffer: its `view`, the `call` that failed and the `hresult`. The next page tries again |
| `clock.copied` | Only with the diagnostic methods, at most every 10 s while records come: how long they took from the count of the performance counter that they carry to the copy (`p50Us`, `p95Us`, `maxUs`), and their `count` |

## What a page cannot do

It cannot call Tauri's commands (the shell declares no capability), open a window other than through `shell.openWindow`,
leave the UI's page, download a file, show a script dialog, or get a permission such as the microphone. Every window is
muted, `muted` in `window.opened` is what the engine answered when it was asked after that, and a page that plays sound
anyway is reported as `UI_AUDIO_EMITTED`. Only a debug build with the feature `unmuted-control` mutes none, and the title
of its windows says so ([drill-kit.md](drill-kit.md#without-the-mute)).

The engine has no network: its arguments let no name and no address resolve and use no proxy. This matters on runtime 158
even for what the shell blocks. A blocked navigation still sends its request, and the first request that a page makes after
a blocked `window.open`, whatever its address, is not handed to the shell but sent to port 80 of this machine. Without a
network that request fails, so the page's side of the hop sends a failed batch again, and the shell handles a repeated batch
once.

## Running it

Build the programs and the pages, unpack the runtime that ADR-0019 pins, and assemble an app root outside the repository:

```sh
cargo build --release -p utai-guardian -p utai-core -p utai-audio-engine -p utai-shell-tauri
python tools/ci/run_ui.py --work WORK
python tools/dev/app_root.py --out ROOT --programs TARGET/release --runtime RUNTIME --ui WORK/dist
```

`WORK/slice-page` in place of `WORK/dist` gives the slice test page (`ui/test-pages/slice`), which plays, pauses, stops,
exports, opens windows and sets the language of the interface (docs/dev/core.md, "Settings"). It also shows whether there
is a document, and has the buttons with which the user goes on without one (docs/dev/core.md, "The document at work").
Its reading `core` is what `shell.coreLink` says: the state, and the code and the detail of the error. `engine` is the
same for `engine.status`. `engine-heard` keeps every state of audio that the page has heard with its time, because
`restarting` can be over before anybody has read it, and `engine-drawn` has each state with the time of the first frame
that showed it. While the sound stays off until the user asks for it, the page has the button "Start the sound again"
(docs/dev/core.md, "While audio is away"). When a Play was answered `accepted: false`, the page says so until the next
command. `lost-windows` has the id and the error of each `shell.windowLost`. After each new
link the page asks for the tasks, so that an export that ended while core was away is shown with its end. Only
the choice of the language and what the page says about the settings, the document and the playback are translated; the
rest of the page is English. `WORK/log-page` gives the log test page
(`ui/test-pages/log`), which lists the log files and shows one chain of them, follows it or goes back to its start
([logs.md](logs.md#reading)); it is English. `WORK/clock-page` gives the [clock test page](#the-clock-test-page).
`WORK/lyric-page` gives the lyric test page (`ui/test-pages/lyric`), one field for lyrics typed with an input method. It
counts the compositions, the commits and the keys that the input method took. Enter commits the text as the name of a
track that the page makes, so core's line `core.docCommitted` shows each commit: `clientSeq` is the number of the attempt
x 100 + the number of the commit in it, from 1. When another document takes the place of the first (`doc.changed` with
`refetch`), the page adds its track again. Escape empties the field and starts the next attempt. A button takes the
focus out of the field; keys count there too. The output `view` holds all readings and the text of the field as JSON, for
`shell-screen` ([drill-kit.md](drill-kit.md#checks-on-the-shown-desktop)). The page is English too. Then start everything with
`ROOT/UtaiEditor.exe`; the logs go to `ROOT/logs/`. Closing the main window
ends the whole program (docs/dev/guardian.md, "The end of the program"). The shell can also be started alone, as
`ROOT/app/<version>/utai-ui.exe` with the variables above. Start the root once through the guardian first: it gives the
engine's helper processes the access to `webview2/` that Windows 10 asks for (docs/dev/guardian.md).
`shell/tauri/icons/icon.ico` is a placeholder until the application icon is drawn.

The real core (`crates/utai-core`, docs/dev/core.md) answers play and stop only while an audio process is connected (the
audio process of `crates/utai-audio-engine`, docs/dev/audio.md, or the test-only `workers/stand-in-audio`), and export
only when the document also has a format and clips. The slice page creates no project, so with audio connected and an
absolute output path its export, which sends no range, gets `EXPORT_RANGE_EMPTY`. For hand runs of the shell alone,
`workers/stand-in-core` (test builds only) still takes core's place: `stand-in-core --run-id RUN` serves the core pipe
of that run, answers play, pause, stop and export as the slice page expects, gives no value for any setting, has an empty
document, and refuses every other request. Start it first and give the shell the same `UTAI_RUN_ID`. It never sends
`engine.status` or `doc.changed`, so a page that had asked for the settings or the document in vain before it started
keeps its message.
Its options `--answer-delay-ms`, `--close-after-ms`, `--role` and `--major` make it slow, drop the connection, or
announce a peer that the shell refuses.

## The clock test page

`ui/test-pages/clock` shows how the clock record ([protocol.md](protocol.md)) reaches a window, for a person and for UI
Automation. As long as the audio process does not serve its clock pipe, the sources stay empty in both shells.

Each button has its answer beside it, in the element `<button>-answer`: `none` before the first press, then
`<number of the press>: ` and `waiting`, the answer, or `failed: ` with the error. The numbers begin at 1 again when the
page is loaded again.

| Button | Does and answers |
| --- | --- |
| `open-window` | Opens a window of the page: its id |
| `map` | Asks the shell to let the writer map the shared buffer (`diag.clockMapping`): the result as JSON |
| `channel` | Opens a Tauri channel for the records (`diag.clockChannel`): the result as JSON |
| `stress-copy` | For 30 s compares what the window gets with the pattern whose number is its `epoch`: in shell A the first 128 bytes of the buffer, read again and again; in shell B each message that is an `ArrayBuffer` of 128 bytes. The answer has `attempts`, `accepted`, `different` (accepted records with another number than the one before), `badSequence`, `badChecksum`, `badOther` (a wrong magic, version, size or reserved field), and `misfits` (accepted records with a field that the pattern does not have) |
| `stress-mapped` | The same for the record that the writer itself keeps in the bytes 128 to 255 of the buffer; the number of its pattern is its sequence number |
| `read` | The record and the counter of the page at the press: `anchorTimelineFrame`, `anchorQpc`, `qpcFrequency`, `rate`, `counter`, `playhead`, and `roundTripUs` of the page's clock mapping |
| `release` | Releases the shared buffer |
| `write-byte` | Writes into the shared buffer the byte that is there already. The buffer is read-only for the page, so this should end the renderer; `written` means that it was not |
| `reload` | Loads the page again |

Only shell A with the diagnostic methods serves those of `map` and `channel`; everywhere else both answers are
`IPC_METHOD_NOT_FOUND`.

The readings `clock-*` are those of the window's own reader, `mapped-*` those of the writer's record in the buffer, and
`channel-*` those of the channel. Each has `records`, `last` (sequence and epoch), `steps-back`, the counts of the reader
(`reads`, `retries`, `bad-sequence`, `bad-checksum`, `kept`, `last-good-age`) and `values`: the type and the length of the
shared buffer, which is 0 after its release, or of each kind of message with their number. The reader never goes back
within an epoch, so `steps-back` comes from a look of the page's own at what it was given. The page also shows `window`,
`sync`, `visibility`, `visibility-changes`, `frames`, and `gone`: the windows whose page said through a `BroadcastChannel`
that it goes away, which nothing promises.

In shell A the page looks at the shared buffer once per animation frame. A step back that ends before the next frame is
not seen, and a hidden window gets no frames: `clock-*` and `mapped-*` then stand still, except `last-good-age`. The
button `read` is one more read of the buffer, so its answer can be from a newer record than `clock-last`.

## Driving the windows in tests

The independent [drill kit](drill-kit.md) drives the slice page with Windows UI Automation, covering Play, Stop, extra
windows, export and main-window close. It checks page readings and counters, engine pins, process containment, desktop
isolation and the crash of a window's renderer. Its pure controls and real-process rehearsals run without WebView2; the
assembled windowed run still needs a real machine. Engine-loss recovery, starts with policies and navigation/permission
behavior continue to need their named machine cases or hand checks. Unit tests cover the decisions about accepted
engines, arguments, addresses and messages, and what is logged about policies. On each new runtime, check by hand that a
navigation to a foreign host fails as a name that does not resolve and that no query reaches the resolver of the machine:
the engine's arguments map every name to `^NOTFOUND`, and Chromium has already renamed that marker once (it was
`~NOTFOUND`). Check also, on a test machine, that a policy with a switch of its own does not reach the command line of the
browser process: the shell itself does not notice such a switch, and that variables hide the policies was measured with
runtime 158 (on Windows 10 and Windows 11), not with a later one. That `DowngradeVersion` cannot move a runtime given by
its folder is inferred from its purpose, to choose among installed runtimes. It has not been measured, because that needs
an installed runtime newer than ours, and Microsoft's description leaves it open: there this policy goes before
`BrowserExecutableFolder`, which does replace the folder of the call. If it moved the runtime, the check of the running
engine would refuse the start. The kit judges both shells. Select one with `--shell tauri` (default) or
`--shell electron`. Shell B also has `tools/dev/electron_checks.py` for the starts it must refuse and
`tools/dev/electron_windows.py` for its windows.

The drill kit driver finds and reads controls with Windows UI Automation. WebView2 158 answers it without any switch, and an
element's `id` is its automation id. No second program of the runtime's version is needed, and the shell has no test-only
channel.

- Invoking a control through UI Automation also works on a desktop that is not shown, so such a test does not disturb the
  person at the machine. The page gets the events of a click (`pointerdown` to `click`, marked as trusted), but no movement,
  no real position and no key.
- Tests of real pointer and keyboard input have to inject it with `SendInput`, which reaches the shown desktop only. They
  belong in a virtual machine. This part has not been tried yet.

Shell B answers in the same way, without a switch and from its start: it turns on the pages' accessibility tree itself
before its first window, and its test plans give it the data folder alone, as the assembled plan does
(`docs/dev/shell-electron.md`).
