// SPDX-License-Identifier: GPL-3.0-or-later
// The log, the link to the guardian and the end of this process. main.ts imports this module first, so that a fault in
// any other one is logged.
import { app } from "electron";
import { SESSION_DONE, SHELL_REFUSED } from "../../../../ui/src/generated/protocol/methods.ts";
import { finish } from "../plain/finish.ts";
import { GuardianLink } from "../plain/guardian.ts";
import { line, panicFields } from "../plain/log.ts";
import type { EventName } from "../plain/log.ts";
import { exitCodeText } from "../plain/losses.ts";
import { windowRefusal } from "../plain/pins.ts";
import type { Refusal } from "../plain/pins.ts";
import { SHELL } from "../plain/settings.ts";
import { Start } from "../plain/start.ts";
import type { Step } from "../plain/start.ts";

const { pid } = process;
const run = process.env.UTAI_RUN_ID ?? "";
let firstLine: number | undefined;
let ending = false;
let exited = false;
let closeLink = () => {};

/** How far the start has come. */
export const start = new Start();

/** main.ts connects it. What the shell reports about itself is told here from the first check on. */
export const guardian = new GuardianLink(log, () => refuse(windowRefusal("the connection to the guardian ended")));

/** Writes an event to stdout, which the guardian puts into the log. On Windows a write to a pipe returns when it is done. */
export function log(event: EventName, fields: object): void {
  // Scripts go on after app.exit, and the windows that it destroys still send events.
  if (exited) return;
  firstLine ??= performance.now();
  process.stdout.write(`${line({ time: Date.now(), pid, run, role: SHELL }, event, fields)}\n`);
}

/** Logs an event that ends a step of the start, while it goes on. `next` is the step after it; with null it is over. */
export function logStep(event: EventName, fields: object, next: Step | null): void {
  const now = performance.now();
  log(event, start.stamp(fields, Math.floor(now - (firstLine ?? now)), next));
}

/**
 * Ends the process. `lines` writes what is still to be said; behind it the relay of the clock stops, and the link to core
 * is closed and writes its counts. Code 0 is the end that the user wanted, and the guardian hears a goodbye. The process
 * ends once what the guardian was told has left, within a second.
 */
export function end(code: number, lines: () => void): void {
  if (ending) return;
  ending = true;
  finish({
    writeLines: lines,
    closeLink,
    sayLast: (said) => {
      if (code === 0) guardian.tell(SESSION_DONE, {});
      guardian.end(said);
    },
    exit: () => {
      exited = true;
      app.exit(code);
    },
  });
}

/** Says the goodbye while the shell goes on. Nothing is told after it, so the `end` that follows says no second one. */
export function sayGoodbye(): void {
  guardian.tell(SESSION_DONE, {});
  guardian.end(() => {});
}

/** Whether `end` has run: what comes after an await asks this before it starts anything. */
export function ended(): boolean {
  return ending;
}

/** Runs `f` after the current event, unless the process ends by then. */
export function later(f: () => void): void {
  setImmediate(() => {
    if (!ending) f();
  });
}

/** What `end` does to the link to core and to the relay of the clock. */
export function atEnd(close: () => void): void {
  closeLink = close;
}

/** The shell may not start or cannot go on. */
export function refuse({ error, exitCode }: Refusal): void {
  end(exitCode, () => {
    const fields = { error, exitCode: exitCodeText(exitCode) };
    // Every refusal comes before the link to the guardian is up, so the guardian has it only as the exit code.
    if (exitCode !== 1) log(SHELL_REFUSED, fields);
    else log("shell.failed", start.open === null ? fields : { ...fields, step: start.open });
  });
}

/** A fault of this process's own code: the shell ends with code 1. */
export const panic = (thrown: unknown) => end(1, () => log("shell.panic", panicFields(thrown)));
process.on("uncaughtException", panic);
process.on("unhandledRejection", panic);
// Without these a broken pipe would be such a fault, and its line would go to the same pipe.
process.stdout.on("error", () => {});
process.stderr.on("error", () => {});
