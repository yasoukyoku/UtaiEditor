// SPDX-License-Identifier: GPL-3.0-or-later
// Ticks of the performance counter. Node reads the counter but gives nanoseconds, and it cannot tell the frequency.
import type { QpcSync } from "../../../../ui/src/generated/protocol/types.ts";

const NANOSECONDS = 1_000_000_000n;

export class QpcClock {
  readonly #nanoseconds: () => bigint;
  /**
   * Ticks per second: assumed until the hello of core gives the real number. A page maps its time with the pair that it
   * gets, so its mapping is right with either; only the ticks of a clock record need the real one.
   */
  frequency = 10_000_000;

  /** `nanoseconds` is process.hrtime.bigint. */
  constructor(nanoseconds: () => bigint) {
    this.#nanoseconds = nanoseconds;
  }

  now(): QpcSync {
    return { qpc: this.#ticks(this.#nanoseconds()), qpcFrequency: this.frequency };
  }

  /**
   * Reads this moment once and gives a function that tells it in ticks, by the frequency known when it is called: a start
   * read before core's hello is then counted in the real frequency too.
   */
  since(): () => number {
    const nanoseconds = this.#nanoseconds();
    return () => this.#ticks(nanoseconds);
  }

  #ticks(nanoseconds: bigint): number {
    // The nanoseconds are cut off from the ticks, so the nearest tick is the one that was read.
    return Number((nanoseconds * BigInt(this.frequency) + NANOSECONDS / 2n) / NANOSECONDS);
  }
}
