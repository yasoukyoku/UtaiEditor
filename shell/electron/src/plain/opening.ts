// SPDX-License-Identifier: GPL-3.0-or-later
// What main does once the engine is ready, made from the calls it needs, so that the tests need no web engine;
// src/main/main.ts wires it.
import { english } from "./log.ts";
import { windowRefusal } from "./pins.ts";
import type { Refusal } from "./pins.ts";

/** The calls that opening the main window makes. */
export interface Opening {
  /** Reads the main page; false when the pages of the UI are missing. */
  readonly find: () => Promise<boolean>;
  /** Whether main has ended meanwhile. */
  readonly ended: () => boolean;
  readonly openMain: () => void;
  readonly startLink: () => void;
  readonly refuse: (refusal: Refusal) => void;
}

/** Opens the main window, and only then lets the link say hello to core. */
export async function open({ find, ended, openMain, startLink, refuse }: Opening): Promise<void> {
  const found = await find();
  // The loss of the guardian can end main while the page is read; then there is no window, and core hears nothing.
  if (ended()) return;
  if (!found) return refuse(windowRefusal("the pages of the UI are missing"));
  try {
    openMain();
  } catch (error) {
    return refuse(windowRefusal(`window: ${english(error)}`));
  }
  // Only a shell whose engine passed its check and whose main window stands says hello to core.
  startLink();
}
