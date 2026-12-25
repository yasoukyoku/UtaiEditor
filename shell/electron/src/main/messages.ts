// SPDX-License-Identifier: GPL-3.0-or-later
// Takes the messages of the pages and the events of the link to core, and carries out what src/plain makes of them.
import { ipcMain } from "electron";
import { randomUUID } from "node:crypto";
import type { ShellWindows } from "../../../../ui/src/generated/protocol/types.ts";
import type { QpcClock } from "../plain/clock.ts";
import { ClockRelay } from "../plain/clockRelay.ts";
import { CoreRelay } from "../plain/coreRelay.ts";
import { Hop } from "../plain/hop.ts";
import type { Effect } from "../plain/hop.ts";
import { Link } from "../plain/link.ts";
import type { Pipe, PipeOpen } from "../plain/pipeOpen.ts";
import { config } from "../plain/settings.ts";
import type { Own } from "../plain/settings.ts";
import { atEnd, end, ended, guardian, later, log, panic, sayGoodbye } from "./ending.ts";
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

  const closeCore = () => {
    const generation = relay.stop();
    if (link?.stop()) log("core.closed", { generation });
  };
  // The guardian ends core and audio as soon as it hears the goodbye, so their links end before it.
  const userCloses = () => {
    closeCore();
    records?.stop();
    sayGoodbye();
  };
  const windows = new Windows(hop, act, userCloses, () => end(0, closeCore), before);
  guardian.onCoreOff((error) => act(hop.coreStaysOff(error)));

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
          later(() => open(effect));
          break;
      }
    }
  }

  function open(asked: Effect & { kind: "openWindow" }): void {
    const { label, page, id, window } = asked;
    const { windowId, error } = windows.openNew(window);
    if (error) act(hop.windowNotOpened(asked, { windowId, error }));
    else act(hop.answer(label, page, { kind: "response", id, result: { windowId, ownerToken: randomUUID() } }));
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
