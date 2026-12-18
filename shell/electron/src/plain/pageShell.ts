// SPDX-License-Identifier: GPL-3.0-or-later
// The one object that the preload script gives a page. It is made here from the two calls of ipcRenderer that it uses,
// so that the tests need no web engine; preload.ts only hands it to the page.
import type { UtaiShell } from "../../../../ui/src/bridge/electronPort.ts";
import type { Channel } from "./channel.ts";
import { Outbox } from "./outbox.ts";

const CHANNEL: Channel = "utai";

/** What the object uses of Electron's ipcRenderer. */
export interface PageIpc {
  invoke(channel: Channel, page: string, message: string): Promise<unknown>;
  on(channel: Channel, listener: (event: unknown, to: string, message: string) => void): unknown;
}

/**
 * The object for one load of a page. `page` is made anew for each load; it tells this page from the one that the window
 * showed before, for which messages may still be under way.
 */
export function pageShell(ipc: PageIpc, page: string): UtaiShell {
  /** Main answers each message once it has taken it, which is what keeps a page that sends without a pause in check. */
  const outbox = new Outbox((message) => ipc.invoke(CHANNEL, page, message));
  return {
    send: (message, withdrawn) => outbox.send(message, withdrawn),
    receive: (deliver) => {
      ipc.on(CHANNEL, (_event, to: string, message: string) => {
        if (to === page) deliver(message);
      });
    },
  };
}
