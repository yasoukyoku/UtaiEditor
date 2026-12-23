// SPDX-License-Identifier: GPL-3.0-or-later
// How far the start has come, so that the log says where the time of a slow start went and which step of a failed one was
// open. The start is over when the main window is on the screen. The steps are those of shell A (docs/dev/shell.md).

export type Step = "preparation" | "engine" | "window" | "page" | "show";

export class Start {
  #open: Step | null = "preparation";

  /** The step that is open, or null when the start is over. */
  get open(): Step | null {
    return this.#open;
  }

  /** The start is at this step now, unless it is over. */
  enter(step: Step): void {
    if (this.#open !== null) this.#open = step;
  }

  /**
   * The fields of an event that is the end of a step while the start goes on, which then has the time since the first line
   * of the log too. `next` is the step after it; with null the start is over.
   */
  stamp(fields: object, sinceFirstLineMs: number, next: Step | null): object {
    if (this.#open === null) return fields;
    this.#open = next;
    return { ...fields, sinceFirstLineMs };
  }
}
