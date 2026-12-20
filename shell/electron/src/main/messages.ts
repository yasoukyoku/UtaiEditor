// SPDX-License-Identifier: GPL-3.0-or-later
// Takes the messages of the pages and the events of the link to core, and carries out what src/plain makes of them.
import { ipcMain } from "electron";
import { randomUUID } from "node:crypto";
import net from "node:net";
import { APPLICATION_ERROR } from "../../../../ui/src/generated/protocol/constants.ts";
import { QpcClock } from "../plain/clock.ts";
import { CoreRelay } from "../plain/coreRelay.ts";
import type { Reply } from "../plain/endpoint.ts";
import { rpcError } from "../plain/envelope.ts";
import { Hop } from "../plain/hop.ts";
import type { Effect } from "../plain/hop.ts";
import { Link } from "../plain/link.ts";
import { english } from "../plain/log.ts";
import { windowRefusal } from "../plain/pins.ts";
import { pipeOpen } from "../plain/pipeOpen.ts";
import type { PipeModule } from "../plain/pipeOpen.ts";
import { config } from "../plain/settings.ts";
import { atEnd, end, later, log, panic } from "./ending.ts";
import { CHANNEL, Windows } from "./windows.ts";

export interface Messages {
  readonly windows: Windows;
  /** Connects to core, if the guardian has told the shell how. */
  startLink(): void;
}

/**
 * `pipe` is the Node-API module that src/main/native.ts has checked and loaded: it gives the hello its start time and
 * opens core's pipe with the checks of utai-ipc, and a socket of Node does the reading and writing.
 */
export function connect(buildId: string, pipe: PipeModule): Messages {
  const clock = new QpcClock(() => process.hrtime.bigint());
  const own = { pid: process.pid, buildId, qpcFrequency: clock.frequency, processStartTime: pipe.processStartTime() };
  const core = config(process.env, own);
  if (core.kind === "off") log("core.disabled", { reason: core.reason, given: core.given });
  const relay = new CoreRelay(core.kind === "off" ? core.reason : null);
  const hop = new Hop(relay, clock);
  const makeSocket = (fd: number) => new net.Socket({ fd, readable: true, writable: true });
  const link =
    core.kind === "off"
      ? null
      : new Link(
          () => pipeOpen(pipe.connect(core.run), makeSocket),
          core.hello,
          core.run,
          clock,
          (event) => act(hop.onLink(performance.now(), event)),
          (stats) => log("link.stats", stats),
        );
  atEnd(() => link?.stop());

  const windows = new Windows(hop, act, () => {
    end(0, () => {
      const generation = relay.stop();
      if (link?.stop()) log("core.closed", { generation });
    });
  });

  function act(effects: Effect[]): void {
    for (const effect of effects) {
      switch (effect.kind) {
        case "log":
          log(effect.event, effect.fields);
          break;
        case "post":
          windows.post(effect.label, effect.page, effect.text);
          break;
        case "load":
          windows.load(effect.label);
          break;
        case "openWindow":
          // Making a window runs its handlers, which must not come between the effects of this event.
          later(() => act(hop.answer(effect.label, effect.page, open(effect))));
          break;
      }
    }
  }

  function open({ id, window }: Effect & { kind: "openWindow" }): Reply {
    try {
      return { kind: "response", id, result: { windowId: windows.openNew(window), ownerToken: randomUUID() } };
    } catch (error) {
      const { error: failed } = windowRefusal(`window: ${english(error)}`);
      return { kind: "error", id, error: rpcError(APPLICATION_ERROR, failed) };
    }
  }

  // Returning takes the message: the page's next one may come (src/plain/outbox.ts). Electron would hand a fault of the
  // handler to the page, so it is caught here and ends the shell as any other fault of main does.
  ipcMain.handle(CHANNEL, ({ sender, senderFrame }, page: unknown, text: unknown) => {
    try {
      const label = windows.labelOf(sender);
      if (label !== undefined) act(hop.receive(performance.now(), label, senderFrame, page, text));
    } catch (thrown) {
      panic(thrown);
    }
  });
  return { windows, startLink: () => link?.start() };
}
