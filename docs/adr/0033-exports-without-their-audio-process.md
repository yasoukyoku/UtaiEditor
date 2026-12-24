# ADR-0033: An export whose audio process died ends as failed or lost

- Status: Accepted
- Date: 2026-12-24

## Context

ADR-0013 item 25 lets a running export end as failed when the audio process dies. Failed tells the user that there is no new file. But the audio process writes a partial file and gives it its name at the end (ADR-0008 item 11), and it can die before that step, after it, or between the step and the message about it. What core knows at that moment is the same in all three cases: no message came.

The files tell more. The step that gives the new file its name takes the partial file away. So a partial file that is still there, and that nobody writes, shows that there is no new file.

## Decision

1. Supersedes ADR-0013 item 25. If the audio process dies, the guardian restarts it. While it restarts, the transport shows that audio is restarting, with its error code (the transport state machine is ADR-0008's). Held auditions are silent. The transport comes back paused at the last published position. Running exports end as items 2 and 3 say.
2. Core looks at the partial file of each export whose end the dead process had not told. If the file is there and nobody writes it, core removes it, and the export ends as failed: there is no new file. In every other case the export ends as lost (ADR-0003 item 5b), and the message says that the path can have the new file, an old one or none. Both carry the diagnosis of ADR-0013 item 11. An export whose cancel the audio process had accepted ends as ADR-0003 item 5a says, whatever core finds.
3. The same holds for an export that the audio process no longer knows, and for one that a core before had begun (ADR-0013 item 25a).

## Consequences

- The user is never told that a finished file does not exist, and looks at the file only when nobody can tell.
- A partial file that is removed proves an end without a result. A partial file that is held, or whose drive is away, proves nothing, and core tries again when it starts the next time.
- An export that died before it made its partial file ends as lost, although it left nothing.

## Alternatives considered

- Failed in every case, as before. Not chosen: it can be untrue.
- Lost in every case. Not chosen: most of these exports have left their partial file, so the reason is known, and the user would look for a file that cannot be there.
- Completed when the target file is there. Not chosen: a file of that name can be older than the export.
