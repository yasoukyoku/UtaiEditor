// SPDX-License-Identifier: GPL-3.0-or-later
// The data folder of the engine belongs to one main process at a time. That of the last run can hold it for seconds after
// its window has gone, and the user can start the program again meanwhile. So the shell tries again, as shell A does.
import { windowRefusal } from "./pins.ts";
import type { Refusal } from "./pins.ts";

/** The calls that taking the folder makes, so that the tests need no web engine. */
export interface DataFolder {
  /** Whether the folder is ours now. */
  readonly take: () => boolean;
  /** Logs a try after which comes another one. */
  readonly log: (fields: object) => void;
  readonly wait: (ms: number) => void;
}

/** The time before the next try. It doubles from the first to the last value. */
const FIRST_PAUSE_MS = 200;
const LAST_PAUSE_MS = 1000;
/** With the pauses that is about a minute. A shell that ends has let the folder go long before, so this one runs on. */
const MAX_TRIES = 61;

export function takeDataFolder({ take, log, wait }: DataFolder): Refusal | null {
  let pause = FIRST_PAUSE_MS;
  for (let attempt = 1; !take(); attempt += 1) {
    if (attempt === MAX_TRIES) return windowRefusal("another shell uses this data folder");
    log({ attempt });
    wait(pause);
    pause = Math.min(2 * pause, LAST_PAUSE_MS);
  }
  return null;
}
