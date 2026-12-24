// SPDX-License-Identifier: GPL-3.0-or-later

/** How long the end of the shell waits until what it said last is on the wire, as in shell A. */
const LAST_WORDS_MS = 1000;

/** The steps of the end, in their order. */
export interface End {
  /** Writes the last lines of the log. */
  readonly writeLines: () => void;
  /** Closes the link to core and that to audio's clock. */
  readonly closeLink: () => void;
  /** Says the last words to the guardian and calls `said` once they have left. */
  readonly sayLast: (said: () => void) => void;
  readonly exit: () => void;
}

/**
 * Ends the shell: its last lines, the links to core and to audio's clock, the last words to the guardian, the exit. An
 * error that nothing caught ends the shell through here as well, and a step may then throw again; whatever a step throws,
 * the next one runs and the process ends. It also ends when the last words never leave, because the guardian reads nothing
 * or the code of the link is at fault: the limit is a timer of its own. An error of the link to core's own code does not
 * come here: that link fails by itself and the shell keeps its windows (link.ts).
 */
export function finish({ writeLines, closeLink, sayLast, exit }: End): void {
  try {
    writeLines();
  } catch {
    // The line could not be written, so this could not be either.
  }
  try {
    closeLink();
  } catch {
    // The line above already says why the shell ends.
  }
  let over = false;
  const leave = () => {
    if (over) return;
    over = true;
    clearTimeout(limit);
    exit();
  };
  const limit = setTimeout(leave, LAST_WORDS_MS);
  try {
    sayLast(leave);
  } catch {
    leave();
  }
}
