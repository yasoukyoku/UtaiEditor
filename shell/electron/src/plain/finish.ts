// SPDX-License-Identifier: GPL-3.0-or-later

/**
 * Ends the shell: its last line, the link, the exit. An error that nothing caught ends the shell through here as well,
 * and closing the link may then throw again; whatever a step throws, the next one runs and the process ends. An error
 * of the link's own code does not come here: the link fails by itself and the shell keeps its windows (link.ts).
 */
export function finish(writeLine: () => void, closeLink: () => void, exit: () => void): void {
  try {
    writeLine();
  } catch {
    // The line could not be written, so this could not be either.
  }
  try {
    closeLink();
  } catch {
    // The line above already says why the shell ends.
  }
  exit();
}
