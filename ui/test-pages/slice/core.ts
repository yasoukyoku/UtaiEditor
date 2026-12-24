// SPDX-License-Identifier: GPL-3.0-or-later
// What this window knows of core: whether the shell has a link to it, and what plays and exports as far as core has said
// (docs/dev/shell.md, "Core"). SlicePage.tsx only draws this state.
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import { IPC_PEER_GONE } from "../../src/generated/protocol/constants.ts";
import type { CoreLink, ErrorObject, Task, TransportChanged } from "../../src/generated/protocol/types.ts";

export interface CoreState {
  /** Null until the shell has said it, which it does at the start of each page. */
  readonly link: CoreLink | null;
  /** Null while nobody can say it: until core has told it, and while core is away. */
  readonly transport: TransportChanged | null;
  /**
   * How many Stops of the report window this window has heard of. A Play says it, so that audio refuses one that is older
   * than the last Stop. It stays while core is away, and is missing until core has told of it.
   */
  readonly stops?: number;
  /** The task that changed last. It is lost if core does not know it any more and it had not ended. */
  readonly task: Task | null;
}
export const UNKNOWN: CoreState = { link: null, transport: null, task: null };

/**
 * Keeps `show` told about core until `stop`, and `failed` about each task that failed while this window showed it as
 * running.
 */
export function followCore(
  bridge: Pick<ShellBridge, "request" | "onNotification">,
  show: (state: CoreState) => void,
  failed: (error: ErrorObject) => void,
): { stop(): void } {
  let state = UNKNOWN;
  let stopped = false;
  const update = (change: Partial<CoreState>) => {
    state = { ...state, ...change };
    if (!stopped) show(state);
  };
  const follow = (task: Task) => {
    update({ task });
    if (task.error !== undefined && !stopped) failed(task.error);
  };
  /** `complete`: core knows of every export that audio has. */
  const readTasks = (complete: boolean) => {
    bridge.request("task.list", {}).then(
      ({ tasks }) => {
        const { task } = state;
        if (task?.state === "running") {
          const now = tasks.find(({ taskId }) => taskId === task.taskId);
          if (now !== undefined) follow(now);
          else if (complete) update({ task: { ...task, state: "lost" } });
          return;
        }
        // This window may not have heard of the newest one.
        const [newest] = tasks.toSorted((a, b) => Date.parse(b.startedAt) - Date.parse(a.startedAt));
        if (newest !== undefined) update({ task: newest });
      },
      // Without the link there is no answer, and the next link leads to the next question.
      () => {},
    );
  };
  const stops = [
    bridge.onNotification("shell.coreLink", (link) => {
      update(link.state === "up" ? { link } : { link, transport: null });
      if (link.state === "up") readTasks(false);
    }),
    // Core sends it to every shell that connects. It knows the exports of the core before it once audio has told them.
    bridge.onNotification("engine.status", ({ state: engine, error }) => {
      const off = engine === "down" && error !== undefined && error.code !== IPC_PEER_GONE;
      if (engine === "running" || off) readTasks(true);
    }),
    bridge.onNotification("transport.stateChanged", (transport) => update({ transport, stops: transport.stops })),
    bridge.onNotification("task.updated", ({ task }) => follow(task)),
  ];
  return {
    stop() {
      stopped = true;
      for (const stop of stops) stop();
    },
  };
}

/** The link in a few words. */
export function describeLink(link: CoreLink | null): string {
  if (link === null) return "unknown";
  return link.error === undefined ? link.state : `${link.state}: ${link.error.code}: ${link.error.englishDetail}`;
}
