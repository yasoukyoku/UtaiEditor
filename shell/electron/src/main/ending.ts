// SPDX-License-Identifier: GPL-3.0-or-later
// The log and the end of this process. main.ts imports this module first, so that a fault in any other one is logged.
import { app } from "electron";
import { SHELL_REFUSED } from "../../../../ui/src/generated/protocol/methods.ts";
import { finish } from "../plain/finish.ts";
import { line, panicFields } from "../plain/log.ts";
import type { EventName } from "../plain/log.ts";
import { exitCodeText } from "../plain/losses.ts";
import type { Refusal } from "../plain/pins.ts";
import { SHELL } from "../plain/settings.ts";

const { pid } = process;
const run = process.env.UTAI_RUN_ID ?? "";
let ending = false;
let exited = false;
let closeLink = () => {};

/** Writes an event to stdout, which the guardian puts into the log. On Windows a write to a pipe returns when it is done. */
export function log(event: EventName, fields: object): void {
  // Scripts go on after app.exit, and the windows that it destroys still send events.
  if (exited) return;
  process.stdout.write(`${line({ time: Date.now(), pid, run, role: SHELL }, event, fields)}\n`);
}

/** Ends the process. `lines` writes what is still to be said; the link is closed behind it and writes its counts. */
export function end(code: number, lines: () => void): void {
  if (ending) return;
  ending = true;
  finish(lines, closeLink, () => {
    exited = true;
    app.exit(code);
  });
}

/** Whether `end` has run: what comes after an await asks this before it starts anything. */
export function ended(): boolean {
  return ending;
}

/** Runs `f` after the current event, unless the process has ended by then. */
export function later(f: () => void): void {
  setImmediate(() => {
    if (!exited) f();
  });
}

/** What `end` does to the link. */
export function atEnd(close: () => void): void {
  closeLink = close;
}

/** The shell may not start or cannot go on. */
export function refuse({ error, exitCode }: Refusal): void {
  const event = exitCode === 1 ? "shell.failed" : SHELL_REFUSED;
  end(exitCode, () => log(event, { error, exitCode: exitCodeText(exitCode) }));
}

/** A fault of this process's own code: the shell ends with code 1. */
export const panic = (thrown: unknown) => end(1, () => log("shell.panic", panicFields(thrown)));
process.on("uncaughtException", panic);
process.on("unhandledRejection", panic);
// Without these a broken pipe would be such a fault, and its line would go to the same pipe.
process.stdout.on("error", () => {});
process.stderr.on("error", () => {});
