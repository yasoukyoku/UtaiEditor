// SPDX-License-Identifier: GPL-3.0-or-later
// The shell's lines in the log, with one JSON object per line like those of the other processes (ADR-0013 item 17). The
// shell writes them to stdout, and the guardian puts them into the file. Identifiers and sentences are English; data
// values stay as they are, except that no line shows how to reach a pipe of this run.
import { LOG_LINE_MAX_BYTES } from "../../../../ui/src/generated/protocol/constants.ts";
import {
  SHELL_PIN_CHECK,
  SHELL_REFUSED,
  SHELL_RENDERER_GONE,
  SHELL_UI_AUDIO_EMITTED,
} from "../../../../ui/src/generated/protocol/methods.ts";
import type { Role } from "../../../../ui/src/generated/protocol/types.ts";
import { isObject } from "./envelope.ts";

/** The level and the sentence of every event. docs/dev/shell.md says more about the events of the link. */
const EVENTS = {
  "shell.policies": ["info", "This engine reads no policies of the machine."],
  "shell.panic": ["error", "The shell met an error that nothing caught."],
  "shell.failed": ["error", "The shell ends because it cannot go on; the error says why."],
  [SHELL_REFUSED]: ["error", "The shell refused to start."],
  [SHELL_PIN_CHECK]: ["info", "The web engine was compared with the bundled one."],
  "shell.engineFeatures": ["info", "The web engine starts with these features turned off."],
  "shell.engineBusy": [
    "warn",
    "Another shell, mostly that of the last run, holds the data folder. The shell tries again.",
  ],
  "shell.engineMade": ["info", "The web engine is ready for its windows."],
  "shell.accessibility": ["info", "The web engine has these accessibility features turned on."],
  [SHELL_RENDERER_GONE]: ["warn", "A process of the web engine ended or stopped."],
  [SHELL_UI_AUDIO_EMITTED]: ["error", "A page of the UI plays audio."],
  "window.opened": ["info", "A window was opened."],
  "window.shown": ["info", "The main window is on the screen for the first time."],
  "window.closed": ["info", "A window was closed."],
  "window.lost": ["warn", "A window did not come up, or it is gone although the user did not close it."],
  "window.paramsLeftOut": [
    "warn",
    "The guardian does not know the parameters of every window, because they are too large for one message.",
  ],
  "window.notShown": ["warn", "A window could not be shown."],
  "window.navigationBlocked": ["warn", "A page tried to leave the UI."],
  "window.popupBlocked": ["warn", "A page tried to open a window of its own."],
  "window.permissionDenied": ["warn", "A page asked for a permission and did not get it."],
  "page.loaded": ["info", "The first page of the main window has loaded."],
  "page.notLoaded": ["warn", "The page of a window did not load."],
  "page.replaced": ["info", "A page ended because its window shows another document."],
  "page.notificationsMissed": ["info", "Notifications passed while the window had no page."],
  "page.messageDropped": ["warn", "A message from or for a page was dropped."],
  "page.heldDropped": ["warn", "Messages that waited for the link were given up."],
  "page.answerDropped": ["info", "The page that asked is gone; its answer was dropped."],
  "page.notReached": ["warn", "A message could not be handed to a page."],
  "guardian.notSent": ["warn", "A message for the guardian could not be sent."],
  "guardian.notAnswered": ["warn", "The guardian did not say which windows were open before."],
  "clock.connected": ["info", "The first clock record of audio came."],
  // Not a warning: audio does not serve this pipe yet.
  "clock.unreachable": ["info", "No clock record comes from audio."],
  "clock.lost": ["warn", "The connection to audio's clock ended."],
  "core.disabled": ["warn", "The shell runs without a link to core."],
  "core.connected": ["info", "The link to core is up."],
  "core.unreachable": ["warn", "An attempt to connect to core failed."],
  "core.lost": ["warn", "The connection to core ended."],
  "core.closed": ["info", "The shell closed its connection to core."],
  "link.stats": ["info", "The link ended with its final traffic counts."],
  "core.linkFailed": ["error", "The link to core ended by a fault of its own code."],
  "core.protocolError": ["warn", "A message of core broke the protocol."],
  "core.notificationDropped": ["warn", "A notification of core is not passed on."],
  "core.requestRefused": ["warn", "A request of core was refused."],
  "core.clockDropped": ["warn", "Core sent a clock record, which the shell does not take."],
  "core.notSent": ["warn", "A message for core could not be sent."],
  "core.evicted": ["warn", "A request for core was given up to make room."],
} as const;
export type EventName = keyof typeof EVENTS;

/** Who writes a line, and when. */
export interface Head {
  /** Milliseconds since 1970. */
  readonly time: number;
  readonly pid: number;
  readonly run: string;
  readonly role: Role;
}

/** The guardian takes no longer line, counted without its end. */
const MAX_LINE_BYTES = LOG_LINE_MAX_BYTES;
const MAX_TEXT_LENGTH = 2048;

/** The line of an event, without its end. */
export function line(head: Head, event: EventName, fields: object): string {
  const [lvl, msg] = EVENTS[event];
  const json = JSON.stringify(fields, (_, value: unknown) => {
    if (typeof value === "string") return clean(value);
    if (!isObject(value)) return value;
    return Object.fromEntries(Object.entries(value).map(([name, member]) => [clean(name), member]));
  });
  const cleaned = JSON.parse(json) as { error?: { code?: unknown } | null };
  const code = cleaned.error?.code;
  const text = (f: object) =>
    JSON.stringify({
      t: timestamp(head.time),
      lvl,
      role: head.role,
      pid: head.pid,
      // Node does not know the id of its thread.
      tid: 0,
      run: head.run,
      evt: event,
      msg,
      f,
      code: typeof code === "string" ? code : undefined,
    });
  const whole = text(cleaned);
  return Buffer.byteLength(whole) > MAX_LINE_BYTES ? text({ cutBytes: Buffer.byteLength(json) }) : whole;
}

/** In local time, with the offset that this time has. */
function timestamp(time: number): string {
  const zoneOffset = -new Date(time).getTimezoneOffset();
  const local = new Date(time + zoneOffset * 60_000).toISOString().slice(0, -1);
  const two = (value: number) => String(value).padStart(2, "0");
  const minutes = Math.abs(zoneOffset);
  return `${local}${zoneOffset < 0 ? "-" : "+"}${two(Math.floor(minutes / 60))}:${two(minutes % 60)}`;
}

/** In any spelling that still opens it, also with the backslashes of a JSON text. */
const PIPE_PATH = /[\\/]{2}[.?][\\/]{1,2}pipe[\\/]{1,2}[^\s"']*/gi;
const RUN_ID = /(?<![0-9a-z])[0-9a-f]{32}(?![0-9a-z])/gi;

/**
 * A text for a line. What names a pipe goes first, so that a cut leaves no part of it. Half a surrogate pair, which a cut
 * can leave, would make the guardian take the line for broken JSON.
 */
function clean(text: string): string {
  const safe = text.replace(PIPE_PATH, "[pipe]").replace(RUN_ID, "[run id]");
  const short = safe.length > MAX_TEXT_LENGTH ? `${safe.slice(0, MAX_TEXT_LENGTH)} [cut]` : safe;
  return short.replace(/\p{Surrogate}/gu, "\ufffd");
}

/** A path of this machine and the rest of its line: a path can hold spaces and apostrophes, so nothing shows its end. */
const MACHINE_PATH = /(?:(?<![a-z])[a-z]:[\\/]|\\\\|file:\/\/|(?<![:/])\/\/)[^\r\n]*/gi;

/**
 * An error in words that may stand in the log. The message of an error with a code comes from Node or Electron, which put
 * the path of the pipe or file into it; the code and the failed call say the same without it.
 */
export function english(error: unknown): string {
  if (typeof error === "string") return error.replace(MACHINE_PATH, "[path]");
  if (!(error instanceof Error)) return "panic without message";
  const { name, message, code, syscall } = error as NodeJS.ErrnoException;
  if (typeof code === "string") return syscall ? `${name} ${code} (${syscall})` : `${name} ${code}`;
  return `${name}: ${message}`.replace(MACHINE_PATH, "[path]");
}

/** The fields of `shell.panic`, for whatever was thrown. */
export function panicFields(thrown: unknown): { message: string; location: string | null } {
  return { message: english(thrown), location: thrown instanceof Error ? location(thrown) : null };
}

/** File, line and column of the first frame that is not Node's or Electron's own; theirs begin with "node:". */
function location({ stack = "" }: Error): string | null {
  return /^ {4}at (?!(?:async |.* \()?node:).*[\\/]([^\\/]+:\d+:\d+)\)?$/m.exec(stack)?.[1] ?? null;
}
