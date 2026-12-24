// SPDX-License-Identifier: GPL-3.0-or-later
// Takes the messages of the pages and the events of the link to core, and carries out what src/plain makes of them.
import { ipcMain } from "electron";
import { randomUUID } from "node:crypto";
import { APPLICATION_ERROR } from "../../../../ui/src/generated/protocol/constants.ts";
import type { ShellWindows } from "../../../../ui/src/generated/protocol/types.ts";
import type { QpcClock } from "../plain/clock.ts";
import { ClockRelay } from "../plain/clockRelay.ts";
import { CoreRelay } from "../plain/coreRelay.ts";
import type { Reply } from "../plain/endpoint.ts";
import { rpcError } from "../plain/envelope.ts";
import { Hop } from "../plain/hop.ts";
import type { Effect } from "../plain/hop.ts";
import { Link } from "../plain/link.ts";
import { english } from "../plain/log.ts";
import { windowRefusal } from "../plain/pins.ts";
import type { Pipe, PipeOpen } from "../plain/pipeOpen.ts";
import { config } from "../plain/settings.ts";
import type { Own } from "../plain/settings.ts";
import { atEnd, end, ended, later, log, panic } from "./ending.ts";
import { CHANNEL, Windows } from "./windows.ts";

export interface Messages {
  readonly windows: Windows;
  /** Connects to core and to audio's clock, if the guardian has told the shell how. */
  startLink(): void;
}

/** `openPipe` makes one attempt to open this pipe of a run. `before` are the windows of the shell before this one. */
export function connect(
  own: Own,
  clock: QpcClock,
  openPipe: (run: string, pipe: Pipe) => PipeOpen,
  before: ShellWindows | null,
): Messages {
  const core = config(process.env, own);
  if (core.kind === "off") log("core.disabled", { reason: core.reason, given: core.given });
  const relay = new CoreRelay(core.kind === "off" ? core.reason : null);
  const hop = new Hop(relay, clock);
  const link =
    core.kind === "off"
      ? null
      : new Link(
          () => openPipe(core.run, "core"),
          core.hello,
          core.run,
          clock,
          (event) => act(hop.onLink(performance.now(), event)),
          (stats) => log("link.stats", stats),
        );
  const records =
    core.kind === "off"
      ? null
      : new ClockRelay(() => openPipe(core.run, "audio-clock"), (record) => windows.sendRecord(record), log);
  atEnd(() => {
    records?.stop();
    link?.stop();
  });

  const userEnds = () => {
    end(0, () => {
      const generation = relay.stop();
      if (link?.stop()) log("core.closed", { generation });
    });
  };
  const windows = new Windows(hop, act, userEnds, before);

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
    // The guardian still hears the last words of the shell, and nothing begins any more.
    if (ended()) return;
    try {
      const label = windows.labelOf(sender);
      if (label !== undefined) act(hop.receive(performance.now(), label, senderFrame, page, text));
    } catch (thrown) {
      panic(thrown);
    }
  });
  const startLink = () => {
    link?.start();
    records?.start();
  };
  return { windows, startLink };
}
