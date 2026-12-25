# ADR-0038: Core hears of a Stop that no audio process took

- Status: Accepted
- Date: 2026-12-25

## Context

ADR-0002 item 3b sends the Stop of the report window from the guardian to the audio process, and core hears of it only as of a change of the transport. If audio has ended and waits for its restart, or stays off, there is nobody who could make that change. The next audio process hears the count of the Stops from the guardian, and core hears it from that process. Until then

- the windows show the playback paused at the old place, although the report window has said that it stopped. If audio stays off, that lasts until the user starts the sound again;
- a Play that the user presses after the Stop has the old count. The next audio process takes it for one from before the Stop and refuses it, and the user hears nothing.

The interface starts again by itself (ADR-0030), so a window that comes back while audio is away is an ordinary case.

## Decision

1. Supersedes ADR-0002 item 3b. The Stop of the report window goes from the guardian to the audio process directly. The guardian counts the Stops of a run, and the audio process refuses every start that is older than the last one. Core hears of it as of every change of the transport. If no audio process is linked to the guardian, or the Stop cannot be sent to it, or it ends before it has answered, the guardian tells core the new count. Then the transport is stopped at 0 for core, which tells the windows so with this count and takes back every Play that waits for audio.
2. Only the guardian counts. The count that core knows is the highest one that audio or the guardian has told it, and it never goes down.

## Consequences

- What a window shows agrees with what the report window has said, also while audio is away, and the first Play after the Stop is taken.
- An audio process that is linked but hangs has the Stop and does not answer it. Core hears of that Stop when the process has ended, because the sound can go on until then. A window that comes back before that still shows the playback, and its Play has the old count: it is refused, and the user is told so.
- A Stop to an audio process that is linked still needs no core, and a Stop without audio needs none either: nothing sounds then. If core is away too, the next core hears the count from the next audio process.
- Core can hear of the same Stop twice, from the guardian and from audio, in either order. The count tells it that the second one is no news.

## Alternatives considered

- The guardian tells core of every Stop. Not chosen: core would hear of most of them twice, and the transport that audio tells is the one that is true.
- Only the pages change: they say that a Play was refused. Not chosen as the only step: the windows would still show the old place, and the user would have to press twice.
- Core asks the guardian for the count before each Play. Not chosen: each Play would wait for one more process.
