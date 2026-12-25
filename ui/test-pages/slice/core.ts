// SPDX-License-Identifier: GPL-3.0-or-later
// What this window knows of core: whether the shell has a link to it, and what plays and exports as far as core has said
// (docs/dev/shell.md, "Core"). SlicePage.tsx only draws this state.
import type { errorCodes } from "../../src/generated/error-codes.ts";
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import { IPC_PEER_GONE } from "../../src/generated/protocol/constants.ts";
import type {
  CoreLink,
  EngineStatus,
  ErrorObject,
  Task,
  TransportChanged,
  TransportOp,
} from "../../src/generated/protocol/types.ts";

/** What core says of audio, and when this window heard it. */
export interface Heard {
  readonly status: EngineStatus;
  readonly at: string;
}
export interface CoreState {
  /** Null until the shell has said it, which it does at the start of each page. */
  readonly link: CoreLink | null;
  /** Null while nobody can say it: until core has told it, and while core is away. */
  readonly engine: Heard | null;
  /** All that this window has heard of audio, because `restarting` can be over before anybody has read it. */
  readonly heard: readonly Heard[];
  /** Null as above. When audio ends, core says where it stands, and nothing more of it as long as it stands there. */
  readonly transport: TransportChanged | null;
  /**
   * How many Stops of the report window this window has heard of. A Play says it, so that audio refuses one that is older
   * than the last Stop. It stays while core is away, and is missing until core has told of it.
   */
  readonly stops?: number;
  /** The task that changed last. It is lost if core does not know it any more and it had not ended. */
  readonly task: Task | null;
}
export const UNKNOWN: CoreState = { link: null, engine: null, heard: [], transport: null, task: null };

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
      update(link.state === "up" ? { link } : { link, engine: null, transport: null });
      if (link.state === "up") readTasks(false);
    }),
    // Core sends it to every shell that connects, and the shell to every page that starts later. Core knows the exports
    // of the core before it once audio has told them.
    bridge.onNotification("engine.status", (status) => {
      const { state: audio, error } = status;
      const engine = { status, at: new Date().toISOString() };
      update({ engine, heard: [...state.heard, engine] });
      const off = audio === "down" && error !== undefined && error.code !== IPC_PEER_GONE;
      if (audio === "running" || off) readTasks(true);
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

/**
 * Sends the commands of this window, each with the count of the Stops that the window knows. `refused` hears whether the
 * user has to be told that a Play was not taken: that is an answer like any other and no error, so nothing else says it.
 * With the next command it is over, and nobody has to hear it of a Play that has one after it.
 */
export function commandTransport(
  bridge: Pick<ShellBridge, "request">,
  refused: (refused: boolean) => void,
): (op: TransportOp, stops: number | undefined) => Promise<void> {
  let last = 0;
  return async (op, stops) => {
    const seq = ++last;
    refused(false);
    const { accepted } = await bridge.request("transport.command", { seq, op, stops });
    if (op === "play" && !accepted && seq === last) refused(true);
  };
}

/**
 * Why nothing sounds until the user starts the sound again (docs/dev/core.md, "While audio is away"): audio stays off, or,
 * with the last one, runs without the project.
 */
const UNTIL_ASKED: readonly (keyof typeof errorCodes)[] = [
  "PROC_RESTART_BUDGET_SPENT",
  "PROC_NEVER_READY",
  "PROC_STAYS_OFF",
  "AUDIO_LOAD_ENDED",
];
/** Whether the page offers to start the sound again. */
export function canStartAgain(audio: EngineStatus | undefined): boolean {
  return UNTIL_ASKED.some((code) => code === audio?.error?.code);
}

/** The link, or audio, in a few words. */
export function describeState(told: CoreLink | EngineStatus | null | undefined): string {
  if (told === null || told === undefined) return "unknown";
  return told.error === undefined ? told.state : `${told.state}: ${told.error.code}: ${told.error.englishDetail}`;
}
