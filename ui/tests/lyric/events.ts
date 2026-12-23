// SPDX-License-Identifier: GPL-3.0-or-later
// Made-up key events of the browser, with what the lyric page reads of one.

export const ENTER = { code: "Enter", key: "Enter", keyCode: 13 };
/** The Enter that confirms a composition, as Chromium gives it. */
export const CONFIRMING = { code: "Enter", key: "Process", keyCode: 229, isComposing: true };

export const keyDown = (fields: Partial<KeyboardEvent>) =>
  ({ isComposing: false, altKey: false, repeat: false, ...fields }) as KeyboardEvent;
