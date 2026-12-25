# ADR-0039: A process that waits for the disk does not hang, and giving up is not for ever

- Status: Accepted
- Date: 2026-12-25

## Context

The guardian ends a child that hangs and starts it again (ADR-0013 item 27, ADR-0030 item 1). On a slow disk that went wrong twice:

- A new process begins in the loader of Windows, which reads the program and the libraries that it needs. On a machine with a slow disk the report process had not run one instruction after 10 s. The guardian found it to hang and ended it, so a process that only waited for the disk counted as broken. The same limit rule holds for every child.
- A process that waits for the disk inside Windows goes only when that wait is over. The report process had not gone 10 s after its end. The guardian gave it up and started no other one in that run, so nobody told the user why the screen was empty, for 79 s. In another test the main process of a shell went 21 s after its end, and the interface never came back by itself.

The processor time does not tell a process that waits in its loader from one that runs and waits: both use less than one or two of the steps of about 16 ms in which Windows counts it (measured). The loader itself keeps a sign of whether it is done.

## Decision

1. Supersedes ADR-0028 item 3. Its text stays in force, and a process is judged by it only from when its own code runs. As long as the loader of Windows has a process, its silence says nothing. That does not last for ever: a process that is not loaded after 120 s, or after the time of its start if that is longer, hangs. The log names a process that is still being loaded after 10 s.
2. Supersedes ADR-0030 item 2. Its text stays in force, but the 300 s of a start of the shell count from when the code of the shell runs. Item 1 covers the time before.
3. A process that the guardian has ended and that does not go within 10 s is given up, and nothing is started in its place, because two processes of one kind must never run side by side. The guardian goes on looking for it as long as the program runs. When it has gone, ADR-0030 item 1 applies to that end as to every other end with an exit code, with the same counts. Until then the report window says that UtaiEditor waits for the interface to end. Once the program ends, nothing is started any more, and neither that end nor a sign-out waits for a process that was given up.

## Consequences

- A slow disk makes a start slow, and nothing more. The report window comes late instead of never.
- If the interface was given up and no report process can say so either, core and audio go on without any window. After 120 s of that the guardian ends the program, although the interface could still come back: until then the user has no way to stop the sound or to end the program.
- A process that is stuck in its loader for another reason costs up to 120 s, and a shell up to 300 s, before the next one. A program that runs and is stuck is found as fast as before.
- Core has no restart in its launch plan (ADR-0030 item 1), so a core that was given up stays off, also when it has gone.
- Windows does not document the sign of the loader. A test reads it on every Windows on which the tests run. If it cannot be read, the longer limit holds.

## Alternatives considered

- The processor time as the sign. Not chosen: no number separates the two cases, and with one above both, a program that runs and waits at once would be found only after 120 s.
- A longer limit for every start. Not chosen: a program that is stuck would be found later, and the user waits for it.
- Each program tells the guardian that its first line has run. Not chosen: it needs one more message in every program, also in those that are not ours, and the loader knows it anyway.
- A second process beside the one that was given up. Not chosen: two shells would share one data folder, and two audio processes one device.
- The guardian stops looking after some time. Not chosen: a look is one question about a handle that it holds, and the user would be left without the interface for no reason.
