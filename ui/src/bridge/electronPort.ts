// SPDX-License-Identifier: GPL-3.0-or-later
// The message port of shell B (Electron). The preload script of the window puts one object into the page and moves the
// texts over Electron's message channel, which delivers each of them once and in order
// (shell/electron/src/plain/pageShell.ts).
import type { ShellPort } from "./rpcClient.ts";

/** globalThis.utaiShell in a window of shell B. */
export interface UtaiShell {
  /**
   * Resolves when the main process has taken the message. A few are on their way at once and the rest wait in the
   * preload script, which asks `withdrawn` when the turn of a message comes and then does not send it if it says yes.
   */
  send(message: string, withdrawn?: () => boolean): Promise<void>;
  receive(deliver: (message: string) => void): void;
  /**
   * Gives each clock record to `deliver`, and the newest one again 20 times a second (ADR-0003 item 7b). Each call adds
   * a receiver. Absent in a shell that passes no clock records on.
   */
  clock?(deliver: (record: ArrayBuffer) => void): void;
}

export function electronPort(shell: UtaiShell): ShellPort {
  return {
    receive: (deliver) => shell.receive(deliver),
    send: async (message, signal) => {
      signal?.throwIfAborted();
      let withdrawn = false;
      const ask = signal && (() => (withdrawn = signal.aborted));
      try {
        await shell.send(message, ask);
      } catch (error) {
        throw withdrawn ? signal?.reason : error;
      }
    },
  };
}
