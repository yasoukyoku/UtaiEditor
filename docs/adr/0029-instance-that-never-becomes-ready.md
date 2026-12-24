# ADR-0029: An instance that never becomes ready is not started again without end

- Status: Accepted; item 1 superseded by ADR-0030
- Date: 2026-12-23

## Context

ADR-0013 item 28 counts the restarts of the last 300 seconds. An instance that needs longer than about a third of that for each start that fails never uses up this budget, so it is started again for ever, often with a dump each time.

## Decision

1. Supersedes ADR-0013 item 28. An instance is started again after a failed start and after every end with an exit code except a clean exit, if its launch plan entry allows it: at most three times in any 300 s, after 0 s, 1 s and 5 s. It also stays off after the fourth start in a row that failed or ended before the instance was ready; how long those starts took does not matter, and only readiness sets this count back. In both cases the user sees an error code. The number for the shell's main process is open. (superseded by ADR-0030)
2. An instance that stays off for another reason does so with an error code that the user sees too, also when its launch plan entry allows no restart or when no start of it succeeded, unless it exited cleanly. (settled on 2026-12-23)

## Consequences

- A start that is slow and fails is tried four times, then the user is told.
- An instance that is ready each time and ends slowly again and again is still started again; its own recovery has to end that.

## Alternatives considered

- A longer window. Not chosen: it changes the length of the endless cycle and does not remove it.
- A growing wait without an end. Not chosen: the user would wait for a part that never comes.
