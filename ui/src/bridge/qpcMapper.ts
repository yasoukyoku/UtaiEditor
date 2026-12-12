// SPDX-License-Identifier: GPL-3.0-or-later
// Converts the page's performance.now() to the system counter (QPC) that the clock record is stamped with. The shell's
// main process answers shell.qpcSync with its counter; of several round trips the shortest gives the estimate, and its
// error is at most half of that round trip. Resynchronise at startup, after a window was recreated and after wake.
import type { QpcMapper } from "../generated/protocol/bridge.ts";
import type { QpcMapping, QpcSync } from "../generated/protocol/types.ts";

export interface QpcMapperOptions {
  readonly now?: () => number;
  /** Round trips per synchronisation. */
  readonly samples?: number;
}

export class QpcOffsetMapper implements QpcMapper {
  readonly #ask: () => Promise<QpcSync>;
  readonly #now: () => number;
  readonly #samples: number;
  /** The counter value at performance.now() = 0, and counter ticks per millisecond. */
  #offset = Number.NaN;
  #ticksPerMs = Number.NaN;
  #running: Promise<QpcMapping> | null = null;

  constructor(ask: () => Promise<QpcSync>, options: QpcMapperOptions = {}) {
    this.#ask = ask;
    this.#now = options.now ?? (() => performance.now());
    this.#samples = options.samples ?? 8;
    if (!Number.isInteger(this.#samples) || this.#samples < 1) throw new RangeError("samples must be a positive integer");
  }

  /** False until the first synchronisation has succeeded; toQpc throws until then. */
  get synchronised(): boolean {
    return !Number.isNaN(this.#offset);
  }

  toQpc(perfNowMs: number): number {
    if (!this.synchronised) throw new Error("the QPC mapping is not synchronised yet");
    return Math.round(this.#offset + perfNowMs * this.#ticksPerMs);
  }

  /** Measures the mapping anew. Concurrent calls share one measurement. A failed one leaves the old mapping in place. */
  resync(): Promise<QpcMapping> {
    this.#running ??= this.#measure().finally(() => {
      this.#running = null;
    });
    return this.#running;
  }

  async #measure(): Promise<QpcMapping> {
    let best: { offset: number; ticksPerMs: number; rttMs: number } | null = null;
    let failure: unknown = null;
    for (let sample = 0; sample < this.#samples; sample++) {
      // One after another: parallel requests would queue behind each other and lengthen every round trip.
      const sent = this.#now();
      let answer: QpcSync;
      try {
        answer = await this.#ask();
      } catch (error) {
        failure = error;
        continue;
      }
      const received = this.#now();
      if (!(answer.qpcFrequency > 0)) {
        failure = new RangeError(`invalid QPC frequency ${answer.qpcFrequency}`);
        continue;
      }
      const rttMs = received - sent;
      if (best === null || rttMs < best.rttMs) {
        const ticksPerMs = answer.qpcFrequency / 1000;
        best = { offset: answer.qpc - (sent + rttMs / 2) * ticksPerMs, ticksPerMs, rttMs };
      }
    }
    if (best === null) throw new Error("no QPC synchronisation round trip succeeded", { cause: failure });
    this.#offset = best.offset;
    this.#ticksPerMs = best.ticksPerMs;
    return { offsetQpc: Math.round(best.offset), rttUs: best.rttMs * 1000 };
  }
}
