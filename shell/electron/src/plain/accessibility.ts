// SPDX-License-Identifier: GPL-3.0-or-later
// How much accessibility the web engine gives the pages from the start. Without a call, Chromium builds a page's tree
// only when the platform asks for it: a UI Automation property read (Name, AutomationId), TextPattern or IAccessible2
// turns it on, and Electron forces it for the screen readers it knows. Chromium also sends an alert when a window is
// made, and whoever answers it turns on the native APIs. A client that makes only MSAA calls that do not turn the mode
// on may then find an empty document on a machine where nothing answers that alert. src/main carries out the call that
// a mode asks for; this file imports no Electron, so the tests need no web engine.
import type { SessionStatsResult } from "../../../../ui/src/generated/protocol/types.ts";

/**
 * The modes a setting could choose. `auto` gives every page its basic tree from the first query and leaves the engine's
 * upgrades for the platform allowed, so that a screen reader still gets the rest of the mode when it asks; `on` is
 * Chromium's complete mode; `off` makes no call and leaves the engine on its own path. A switch of Chromium with a value
 * would lock the mode instead, so none is used.
 */
export type AccessibilityMode = "auto" | "on" | "off";

/** The mode shell B starts in. There is no setting yet. */
export const START_MODE: AccessibilityMode = "auto";

/** What a mode asks of the engine once it is ready, before the first window opens. */
export type AccessibilityCall =
  /** `app.setAccessibilitySupportFeatures(features)`. */
  | { readonly kind: "features"; readonly features: readonly string[] }
  /**
   * `app.setAccessibilitySupportEnabled(true)`: Chromium's complete mode, which turns on nativeAPIs, webContents,
   * inlineTextBoxes and extendedProperties, not all eight features that Electron names.
   */
  | { readonly kind: "complete" }
  /** No call. */
  | { readonly kind: "none" };

export function accessibilityCall(mode: AccessibilityMode): AccessibilityCall {
  switch (mode) {
    case "auto":
      return { kind: "features", features: ["nativeAPIs", "webContents"] };
    case "on":
      return { kind: "complete" };
    case "off":
      return { kind: "none" };
  }
}

/** What the page of a window counted, for the window's last line. */
export interface ClosedCounts {
  readonly stats: SessionStatsResult | null;
  readonly missedNotifications: number;
}

/**
 * The fields of `window.closed`. `features` are the engine's accessibility features read at the close, so that a user's
 * log shows the mode they had, the platform's upgrades included.
 */
export function closedWindowFields(
  window: string,
  { stats, missedNotifications }: ClosedCounts,
  features: readonly string[],
): { window: string; stats: SessionStatsResult | null; missedNotifications: number; features: string[] } {
  return { window, stats, missedNotifications, features: [...features] };
}
