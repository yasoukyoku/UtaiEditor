// SPDX-License-Identifier: GPL-3.0-or-later
// Which key press commits the text of a lyric field (ADR-0015 item 11 gate 1; UI lint rule 17).

/**
 * Whether this keydown commits the lyric. An Enter with which the user confirms the composition of an input method does
 * not: it comes during the composition (`isComposing`) or with the key code 229, which says that the input method has
 * taken the key. Nor does the repeat of a key that is held down: held a moment too long, the confirming Enter comes
 * again after the composition, as a plain one. Takes the browser's own event; React's keyboard event has no
 * `isComposing`, so a handler of React passes its `nativeEvent`.
 */
export function commitsLyric(event: KeyboardEvent): boolean {
  return !(event.isComposing || event.keyCode === 229 || event.repeat) && event.key === "Enter";
}
