// SPDX-License-Identifier: GPL-3.0-or-later
// Where the windows are, and what the guardian hears of them, so that the next start of the shell can open them again
// (docs/dev/shell.md). src/main/windows.ts reads the places and applies them.
import { MAX_MESSAGE_BYTES } from "../../../../ui/src/generated/protocol/constants.ts";
import type { ShellWindows, WindowPlace } from "../../../../ui/src/generated/protocol/types.ts";

/** A window or a screen, in one unit for both. */
export type Area = Pick<WindowPlace, "x" | "y" | "width" | "height">;

/** The rest of a message beside the windows in it is far shorter. */
const ROOM_FOR_WINDOWS = MAX_MESSAGE_BYTES - 1024;

/** Whether a window there would be on a screen. One of the screens may be gone since it was there. */
export function isOnAScreen(window: Area, screens: readonly Area[]): boolean {
  const meet = (at: number, size: number, from: number, length: number) => at < from + length && from < at + size;
  return screens.some(
    (screen) => meet(window.x, window.width, screen.x, screen.width) && meet(window.y, window.height, screen.y, screen.height),
  );
}

const bytes = (value: unknown) => Buffer.byteLength(JSON.stringify(value));

/**
 * What fits into one message: from the last window on they lose their parameters until it does. `without` is the number of
 * those that have lost some.
 */
export function fitting({ windows, next }: ShellWindows): { told: ShellWindows; without: number } {
  const kept = [...windows];
  let size = bytes({ windows, next });
  let without = 0;
  for (let at = kept.length - 1; at >= 0 && size > ROOM_FOR_WINDOWS; at--) {
    const window = kept[at];
    if (window === undefined || Object.keys(window.params).length === 0) continue;
    size -= bytes(window.params) - "{}".length;
    kept[at] = { ...window, params: {} };
    without += 1;
  }
  return { told: { windows: kept, next }, without };
}
