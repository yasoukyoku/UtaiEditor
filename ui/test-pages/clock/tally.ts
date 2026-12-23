// SPDX-License-Identifier: GPL-3.0-or-later
// Reading one place again and again while a test writes the pattern into it as fast as it can: what the copy and the
// check of the product let through, and whether it is one publication.
import { checkRecord, copyRecord, decodeRecord } from "../../src/bridge/clockRecord.ts";
import type { ClockRecord, WordSource } from "../../src/bridge/clockRecord.ts";
import { RECORD_BYTES } from "../../src/generated/protocol/clock.ts";
import { fits } from "./pattern.ts";

const SLICE_MS = 20;
/** Attempts between two looks at the time. */
const BATCH = 100;

export class Tally {
  readonly #numberOf: (record: ClockRecord) => number;
  readonly #copy = new DataView(new ArrayBuffer(RECORD_BYTES));
  #last: number | null = null;
  #attempts = 0;
  #accepted = 0;
  #different = 0;
  #badSequence = 0;
  #badChecksum = 0;
  #badOther = 0;
  #misfits = 0;

  /** `numberOf` gives the number of the pattern that a record must fit. */
  constructor(numberOf: (record: ClockRecord) => number) {
    this.#numberOf = numberOf;
  }

  take(source: WordSource): void {
    this.#attempts++;
    copyRecord(source, this.#copy);
    const check = checkRecord(this.#copy);
    if (check === "sequence") this.#badSequence++;
    else if (check === "checksum") this.#badChecksum++;
    else if (check !== "ok") this.#badOther++;
    if (check !== "ok") return;
    const record = decodeRecord(this.#copy);
    this.#accepted++;
    if (record.seqBegin !== this.#last) this.#different++;
    this.#last = record.seqBegin;
    if (!fits(record, this.#numberOf(record))) this.#misfits++;
  }

  /** `different` counts the accepted records with another number than the one before. */
  toString(): string {
    return (
      `attempts ${this.#attempts}, accepted ${this.#accepted}, different ${this.#different}, ` +
      `badSequence ${this.#badSequence}, badChecksum ${this.#badChecksum}, badOther ${this.#badOther}, ` +
      `misfits ${this.#misfits}`
    );
  }
}

export const pause = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/**
 * Reads the record at `offset` for `ms`, in slices, so that the page goes on. The buffer is asked for before each slice,
 * because it may have been released or replaced since; a slice runs without a break, so it cannot go away within one.
 */
export async function readForAWhile(tally: Tally, buffer: () => ArrayBuffer, offset: number, ms: number): Promise<void> {
  const end = performance.now() + ms;
  while (performance.now() < end) {
    const view = new DataView(buffer(), offset, RECORD_BYTES);
    const sliceEnd = performance.now() + SLICE_MS;
    while (performance.now() < sliceEnd) for (let attempt = 0; attempt < BATCH; attempt++) tally.take(view);
    await pause(0);
  }
}
