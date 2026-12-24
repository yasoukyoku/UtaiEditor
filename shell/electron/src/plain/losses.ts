// SPDX-License-Identifier: GPL-3.0-or-later
// What the log says about a process of the engine that ended or stopped, in the words of shell A, and how often a window
// gets its page again.
import { RESTART_MAX, RESTART_WINDOW_SEC } from "../../../../ui/src/generated/protocol/constants.ts";
import type { RendererGone } from "../../../../ui/src/generated/protocol/types.ts";

/** Electron's reasons for a lost process. */
const REASONS = {
  "abnormal-exit": "unexpected",
  killed: "terminated",
  crashed: "crashed",
  "launch-failed": "launchFailed",
  oom: "outOfMemory",
  "clean-exit": "normalExit",
  "integrity-failure": "integrityFailure",
  "memory-eviction": "memoryEviction",
} as const;
export type Reason = keyof typeof REASONS;

/** Electron's types of helper processes. */
const HELPERS = new Map([
  ["GPU", "gpuProcessExited"],
  ["Utility", "utilityProcessExited"],
  ["Sandbox helper", "sandboxHelperProcessExited"],
]);

/** Electron gives the exit code as a signed number. */
export function exitCodeText(code: number): string {
  return `0x${(code >>> 0).toString(16).toUpperCase().padStart(8, "0")}`;
}

/** The lost renderers of one window. It gets its page again, unless they keep failing. */
export class RendererLosses {
  readonly #windowId: string;
  #failures: number[] = [];

  constructor(windowId: string) {
    this.#windowId = windowId;
  }

  /** `now` is in milliseconds. The caller loads the page again if the action says so. */
  add(reason: Reason, exitCode: number, now: number): RendererGone {
    return {
      windowId: this.#windowId,
      kind: "renderProcessExited",
      reason: REASONS[reason],
      exitCode: exitCodeText(exitCode),
      action: this.#withinBudget(now) ? "reload" : "none",
    };
  }

  /** Counts a failure, unless there were already as many as a restart budget allows. */
  #withinBudget(now: number): boolean {
    this.#failures = this.#failures.filter((at) => now - at < RESTART_WINDOW_SEC * 1000);
    if (this.#failures.length >= RESTART_MAX) return false;
    this.#failures.push(now);
    return true;
  }
}

/**
 * What becomes of a window whose renderer has ended. None stays without a page (ADR-0015 item 6a): another window is
 * closed, and for the main one the shell ends, which the guardian then starts anew.
 */
export function afterLoss({ windowId, action }: RendererGone): "load" | "close" | "end" {
  if (action === "reload") return "load";
  return windowId === "main" ? "end" : "close";
}

/** A renderer that does not answer. It may come back, so nothing is done. */
export function rendererUnresponsive(windowId: string): RendererGone {
  return { windowId, kind: "renderProcessUnresponsive", reason: "unresponsive", action: "none" };
}

/** What Electron calls a helper, as far as it says; an empty text says nothing. */
export interface HelperNames {
  /** The name of its service, which is not translated. */
  readonly serviceName?: string | undefined;
  /** A name for people, such as `Network Service`; Electron gives it for some helpers only. */
  readonly name?: string | undefined;
}

/**
 * Another helper, which the engine starts again itself; null if it ended in order. Electron names neither a window nor
 * a pid, but most helpers by their service.
 */
export function helperGone(
  type: string,
  reason: Reason,
  exitCode: number,
  { serviceName, name }: HelperNames = {},
): RendererGone | null {
  if (reason === "clean-exit") return null;
  return {
    windowId: "",
    kind: HELPERS.get(type) ?? "unknownProcessExited",
    reason: REASONS[reason],
    exitCode: exitCodeText(exitCode),
    action: "none",
    ...(serviceName ? { serviceName } : {}),
    ...(name ? { name } : {}),
  };
}
