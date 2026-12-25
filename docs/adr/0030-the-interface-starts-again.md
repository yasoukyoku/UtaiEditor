# ADR-0030: The interface starts again, and its report window is a process

- Status: Accepted; item 2 superseded by ADR-0039
- Date: 2026-12-24

## Context

ADR-0002 item 3 lets the guardian start the UI again when the shell's main process is gone, and lets it show a native report window meanwhile. Four things were missing for that:

- ADR-0029 item 1 leaves the number of restarts of the shell's main process open, and ADR-0002 leaves open whether a start that the shell refuses is final.
- A start of the interface can take minutes without a fault. On Windows 11 the creation of a process waits until Windows has read the program. From a drive with 4 MB/s one shell candidate needed 155 to 172 s for its window (measured), and the engine of the other one gives up by itself after 65 or 130 s and has to be asked again.
- The report window needs a place to run. In a test a fault in one thread ended the whole process, as Windows does, so a window inside the guardian can end core, audio and a running export.
- ADR-0002 counts on the job to end every child when the guardian dies. While Windows creates a process for the guardian, that call keeps the guardian's process, and with it the job (measured).

## Decision

1. Supersedes ADR-0029 item 1. An instance is started again after a failed start and after every end with an exit code except a clean exit, if its launch plan entry allows it: at most three times in any 300 s, after 0 s, 1 s and 5 s. It also stays off after the fourth start in a row that failed or ended before the instance was ready; how long those starts took does not matter, and only readiness sets this count back. In both cases the user sees an error code. The same numbers hold for the shell's main process. It is ready when its main window is on the screen; every other process is ready when it has connected to the guardian. An end with which the shell refuses its start (ADR-0015 item 8) is final: a fact was read and is wrong, or the bundled runtime is missing. A fact that could not be read is no refusal. The user can ask for one more start in the report window, and that sets both counts of the shell back.
2. The shell sets no limit of its own to the time of its start, except to its waits for the guardian and for a data folder that another process holds. The guardian ends a start of the shell that has shown no main window after 300 s, counted from the moment when its process runs, and item 1 applies. The report window says after 10 s that the start is slow, and offers the exit. (superseded by ADR-0039)
3. Supersedes ADR-0002 item 2. Its table and all that item 2 says of it stay in force, with one row more:

| Process | Responsibilities | Constraints |
| --- | --- | --- |
| report | The report window of ADR-0002 item 3. The launcher executable, started with another argument. | On demand. No WebView, no graphics API. Holds no state. |

   A guardian that could not start shows this window in its own process, because there is no child yet that a fault could harm.
4. Supersedes the consequence of ADR-0002 that a death of the guardian ends every child. It ends every child at once, unless Windows is creating a process for the guardian at that moment. Then the children run on until that call returns, which can take minutes from a slow drive. Nothing is started in that time.

## Consequences

- The user gets the window back without doing anything. If that does not succeed, the report window says so and offers one more start, the log folder and the exit.
- An interface that fails at each start is tried four times and not without end.
- A start that is stuck, and not only slow, costs the user up to 300 s before the next one, or the exit after 10 s.
- A fault in the report window harms neither the guardian nor the sound.
- After a death of the guardian from a slow drive, playback and exports can go on for a while with nobody who watches them. An export that is not finished then is judged by the next core (ADR-0033).

## Alternatives considered

- A limit inside the shell. Not chosen: the shell cannot tell a slow start from a stuck one, and its limit of 30 s ended starts that would have succeeded.
- A limit of 120 s. Not chosen: one shell candidate needs more from a drive with 4 MB/s.
- The report window as a thread of the guardian. Not chosen: a fault in it ends everything.
- A refused start is tried again like every other end. Not chosen: the next start reads the same and refuses again.
