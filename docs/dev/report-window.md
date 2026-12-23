# Report window

`UtaiEditor.exe` has a small window of its own that speaks when the interface cannot (ADR-0002 item 3). It is a plain
window of Windows with standard controls and has no web engine and no graphics API. Its code is
`crates/utai-guardian/src/report`:

| File | Content |
| --- | --- |
| `state.rs` | What it says and which buttons it has, and when it asks for attention. It reads no clock and calls nothing of Windows |
| `texts.rs`, `texts.tsv` | Its words and their language |
| `window.rs` | The window |
| `mod.rs` | The guardian that could not start, and the process `--report` |

It has two users. A guardian that could not start shows it in its own process. And `UtaiEditor.exe --report` is a program
of its own in the role `report`, a child of the guardian: a fault in the window then harms neither the guardian nor the
sound. The guardian does not start this process yet, so of the states below a user sees only *Not started*.

## A guardian that could not start

This covers every failure before the first child: wrong arguments, a folder of the run or a log that cannot be made, a
plan that cannot be read or is corrupt, the job and the pipe server. There is no child yet that a fault could harm, and
one could not even be started without a log folder. Below its headline the window says one of three things:

- If the plan is missing or damaged, that a part of UtaiEditor is, and that a new installation helps. The plan is a file
  of the program, and the messages about files give advice for those of a user. Its path is in the log.
- Else the message of the error, if it is one of the [few that it knows](#words-and-language).
- Else, as for wrong arguments, to start UtaiEditor again and to report what keeps happening.

The button for the log folder is there if that folder is. What is wrong with arguments also stands on stderr, for whoever
gave them. The guardian exits with 1 once the user has closed the window.

It shows no window, and exits with 1 at once, where nobody would see it. Windows tells which case it is:

| `reason` | What Windows says | Who that is |
| --- | --- | --- |
| `streams` | The process was started with standard streams (`STARTF_USESTDHANDLES`) | A program that takes its output and its exit code: a test, a script, the CI. Explorer gives none |
| `windowStation` | The window station is not visible (`WSF_VISIBLE`) | A service |
| `desktop` | The desktop of the thread gets no input (`UOI_IO`) | A locked machine, or a desktop that a program made for itself |

So a program that starts the guardian gives it at least one standard stream, which can lead nowhere. Without one the
guardian takes it for a user and waits in the window. `subprocess.run` of Python, for one, gives none unless it is told
to.

With diagnostics (the feature `diag` and `UTAI_DIAG=1`) the last two do not count, so that a test can have the window on
a desktop that nobody sees.

## The process

`UtaiEditor.exe --report` takes everything else from the environment that the guardian gives each child: `UTAI_ROLE`,
which must be `report`, `UTAI_RUN_ID`, `UTAI_INSTANCE`, `UTAI_APP_ROOT` and `UTAI_LOG_DIR`. Without them, as when somebody
starts it by hand, it says what is missing on stderr and exits with 1. `--report` must be the first argument.

1. It starts the [crash client](crash-capture.md) and its log.
2. It loads the [libraries](#libraries) and makes the window, which stays hidden.
3. It connects to the guardian. So a report process that is ready can show its window.
4. It beats once a second from the thread of the window: a window that hangs is silent, and the guardian sees that.

`session.shutdown` ends it with `session.done` and exit code 0; it does not wait for the time that a text stays readable.
Without its guardian it exits with 1. A call that fails is `report.failed` in its log, and a failure at the start is exit
code 1. A panic leaves a dump and exits with 101 (`RUST_PANIC_EXIT`). It answers every request with -32601.

No message to it says what to show yet. With diagnostics it reads that from its standard input, one line of JSON with the
facts of `state.rs` for each change. The guardian gives every child an empty input, and a program without the feature
`diag` never reads it, so the process of a user can be shown nothing this way. A press of a button is only logged, except
that the log folder opens.

## States

`state` makes the view from the facts: how it stands with the shell's main process, whether a window was open in this
run, whether audio runs, whether the end of the program has begun, how far a Stop is, and the error.

| State | When | Stop | Try again | Log folder | Exit |
| --- | --- | --- | --- | --- | --- |
| Away | The interface ended after its window was open | yes | | | yes |
| Hung | It is silent for 10 s | yes | | | yes |
| Slow | A start takes 10 s, or one failed and the next one follows | if a window was open | | | yes |
| Keeps closing | It is not started again, and its windows had opened | yes | yes | yes | yes |
| Off | It is not started again, and the last start showed no window | if a window was open | yes | yes | yes |
| Refused | It has refused its start | if a window was open | yes | yes | yes |
| Not started | The guardian could not start | | | if it exists | yes |
| Ending | The end of the program has begun while a report was on the screen | | | | |

Keeps closing, Off, Refused and Not started last until the user does something; the others go by themselves. A window that
goes stays until it was there for 3 s, so that it can be read. That playback and exports go on, and that an exit ends
them, stands there only while audio runs and a window was open before. While a Stop is under way its button is grey.
Afterwards the button and a line say that the playback has stopped, and exports go on while audio runs. If it did not
stop, a line says so while audio runs, and the button can be pressed again.

Off says how many starts in a row showed no window, if more than one did. If only the last one did, its windows had
opened before, and the text has no number.

The close box of a state that lasts is the button for the exit. In the other states it minimises the window, whose
taskbar button stays until nothing is left to say. Esc does nothing.

## How the user notices it

The window does not make itself active when it comes up or changes: a user who types elsewhere types on.
`SW_SHOWNOACTIVATE` does not suffice for that: when the window opens from its taskbar button, Windows now and then
activates it all the same. So while the window changes itself, a hook of its own thread (`WH_CBT`) refuses every
activation.

When the window in front goes, Windows chooses the next one, and that can be the report. So no button gets the keyboard
with the activation: the window itself has it, and Enter, the space bar and letters do nothing until the user goes to a
button. A letter presses a button only together with Alt, although `IsDialogMessageW` would take it alone.

It comes up in the middle of the screen on which the main window was, else of the first one. The taskbar button flashes
three times for a state that lasts, and for Away and Hung while something may sound without an interface. The window
makes no sound.

`SHQueryUserNotificationState` is asked for each new state, and once a second while something waits. While a program fills
the screen or a presentation runs, the window comes up minimised and flashes, and it opens when the screen is free. While
the machine is locked, it flashes once the user is back. A window that the user has minimised stays so when the state
changes. The next report after one that went comes up open and in the middle again, also when the last one was minimised.

The user works it with the mouse or, once it is active, with the keyboard: Tab, Enter for the button that has the
keyboard, and the access keys with Alt. When the button with the keyboard goes or becomes grey, the window itself keeps
the keyboard, and Tab goes on from there. Another button would get the second press of an impatient user, and the last
one is the exit. A button that is not there is also disabled, because a hidden one would still have its access key.

The headline, the lines below it and the note about an exit are one control, so that a screen reader reads them together.
It is a live region:
the window sets `LiveSetting` to assertive (2) through `IAccPropServices::SetHwndProp` and sends
`EVENT_OBJECT_LIVEREGIONCHANGED` with each new text. `announced` in `report.shown` is false if the first call failed. The
control stays an ordinary static text, painted by a procedure of ours in two fonts, because UI Automation takes one that
its owner draws for a picture. Its window text has `&&` for each `&`, as in a path: a single one is lost for a screen
reader. Whether Narrator and NVDA speak each text has not been tried.

## Words and language

The texts are in `locales/<language>/report.ftl`, in the catalogue of the interface (ADR-0013 item 14a).
`tools/ci/gen_report_texts.py` copies them and the messages of a few errors into `texts.tsv`
([ci.md](ci.md#version-error-code-and-report-text-generation)), which the program contains. An error that is not among
them, or that lacks a value that its message names, adds nothing to the window; its code is in the log. The title of
the window is the name of the program in every language, so it is no text of the catalogue.

The language is `ui.language` in `config/settings.json`, which the window only reads. If the file is missing or damaged,
is held by another program for 200 ms, or says `system`, it is the first display language of Windows by the first part of
its tag: `ja`, `zh`, else English.

Every text gets the room that it needs in the message font of Windows at the scaling of its screen, and the window changes
its size with the text. The row of buttons decides its width.

## Libraries

The guardian runs for as long as the program does and needs no window in that time. So the linker makes it load
`user32`, `gdi32`, `comctl32`, `shell32` and `ole32` at the first call into each one (`/DELAYLOAD` in `build.rs`), and
`check_crt_imports.py` fails if one of the libraries of a window is in its import table
([ci.md](ci.md#c-runtime-imports)). A late library that is missing ends a program with an exception. So `window::load`
loads all of them by name from the folder of Windows before anything else of the window runs, and a missing one is an
error like any other: `report.failed` in the log and exit code 1. `build.rs` has the only list of them and gives it to
the linker and to `window.rs`.

`report.manifest` asks for version 6 of the common controls and for windows that Windows does not stretch
(`PerMonitorV2`). The linker embeds it.

## Events

| Event | Level | Writer | Fields |
| --- | --- | --- | --- |
| `report.shown` | info | Both | `state`, `language`, `announced` |
| `report.failed` | error | Both | `error` |
| `report.notShown` | info | The guardian | `reason` |
| `report.started` | info | The process | `diagnostics` |
| `report.pressed` | info | The process | `button`: `stop`, `tryAgain`, `logs` or `exit` |
| `report.shutdown` | info | The process | Those of `session.shutdown` |
| `report.guardianEnded` | warn | The process | |
| `report.panic` | error | The process | Those of a panic ([crash-capture.md](crash-capture.md)) |
| `report.exiting` | info | The process | `exitCode` |

The process also writes `crash.capture`, `crash.channelFailed`, `crash.panicDump` and `link.stats`. A guardian that could
not open its log has none, so there only the window tells what happened.

## Tests

No test shows a window to a user. The tests of `window.rs` make a desktop with `CreateDesktopW` and give it to a thread
of their own, which stays until the process ends: on such a desktop the text services of Windows run in the process
itself, and now and then the end of a thread with an active window waits for them for ever. In the program the thread of
the window is the main thread, so there it does not end before the process either. A test of `tests/guardian_report.rs`
that shows a window starts its own program again on such a desktop, and the programs that it starts there inherit it. The
others start only what shows none. Nobody ever switches to these desktops. Keys are messages that a test hands to its own
window. The tests in `tests/guardian_report.rs` need the feature `diag`:

```
cargo test --locked -p utai-guardian --features diag --test guardian_report
```

One of them listens with UI Automation from another process, as a screen reader does. The full-screen program and the
locked machine are values in the tests, because `SHQueryUserNotificationState` tells of the real ones only. No test opens
the log folder, which would open a window of Explorer.
