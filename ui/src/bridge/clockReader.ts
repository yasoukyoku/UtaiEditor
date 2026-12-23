// SPDX-License-Identifier: GPL-3.0-or-later
// The window's reader of the engine clock (ADR-0003 item 7b). A shell adapter feeds it in one of two ways: attach()
// gives it the read-only shared buffer that keeps getting the newest record, and accept() hands it one binary message
// with one record. It never writes to the shared buffer: a write there crashes the renderer. Whatever it is given, it
// never goes back to an older record of the same epoch.
import { RECORD_BYTES } from "../generated/protocol/clock.ts";
import { CLOCK_READ_ATTEMPTS } from "../generated/protocol/constants.ts";
import type { ClockReader } from "../generated/protocol/bridge.ts";
import type { ClockReaderStats } from "../generated/protocol/types.ts";
import { checkRecord, copyRecord, decodeRecord, isRecordMessage } from "./clockRecord.ts";
import type { ClockRecord, RecordCheck, WordSource } from "./clockRecord.ts";

/** What became of a record: what its check found, or "older" for a good one from before the last good one. */
export type Taken = RecordCheck | "older";

/** Whether a record comes before another one of the same epoch. The number begins again at 0 after 2^32 - 1. */
export const isOlder = (record: ClockRecord, than: ClockRecord): boolean =>
  record.epoch === than.epoch && ((record.seqBegin - than.seqBegin) | 0) < 0;

export class ClockRecordReader implements ClockReader {
  readonly #now: () => number;
  readonly #copy = new DataView(new ArrayBuffer(RECORD_BYTES));
  /** The last good record as bytes; a read that finds the same bytes keeps the same record object. */
  #goodBytes = new Uint8Array(0);
  #good: ClockRecord | null = null;
  #goodAt: number;
  #announced: ClockRecord | null = null;
  #source: WordSource | null = null;
  readonly #listeners = new Set<(record: ClockRecord) => void>();
  #reads = 0;
  #retries = 0;
  #badSequence = 0;
  #badChecksum = 0;
  #kept = 0;

  constructor(now: () => number = () => performance.now()) {
    this.#now = now;
    this.#goodAt = now();
  }

  /** Reads from shared memory from now on. The last good record stays until a new one has been read. */
  attach(buffer: ArrayBuffer, byteOffset = 0): void {
    this.#source = new DataView(buffer, byteOffset, RECORD_BYTES);
  }

  /** Reads through a word source instead of a buffer; the tests use it to interleave a writer with the loads. */
  attachSource(source: WordSource): void {
    this.#source = source;
  }

  /** Stops reading shared memory, for example before the shell closes the buffer. */
  detach(): void {
    this.#source = null;
  }

  /**
   * Takes one record that arrived as a message and announces it. Returns what became of it, which is "size" also for a
   * value that is no ArrayBuffer at all: an error here could keep the message from the receivers after this one.
   */
  accept(message: ArrayBuffer): Taken {
    this.#reads++;
    const result = isRecordMessage(message) ? this.#take(new DataView(message)) : "size";
    this.#ended(result);
    this.#announce();
    return result;
  }

  /** Reads shared memory once and announces a new record. The shell adapter calls it once per animation frame. */
  poll(): void {
    this.#read();
    this.#announce();
  }

  /** The newest good record, or null before the first one. Reads shared memory when there is any. */
  latest(): ClockRecord | null {
    this.#read();
    return this.#good;
  }

  /** Calls back after poll() or accept() found a record that differs from the last announced one. */
  onChange(cb: (record: ClockRecord) => void): () => void {
    const listener = (record: ClockRecord) => cb(record);
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  /**
   * badSequence and badChecksum count the attempts whose copy failed that check. kept counts the reads that brought no
   * record to show, so that the last good one stayed. lastGoodAgeMs is the time since a read last ended in a good
   * record; before the first, since the reader exists.
   */
  stats(): ClockReaderStats {
    return {
      reads: this.#reads,
      retries: this.#retries,
      badSequence: this.#badSequence,
      badChecksum: this.#badChecksum,
      kept: this.#kept,
      lastGoodAgeMs: Math.max(0, this.#now() - this.#goodAt),
    };
  }

  #read(): void {
    if (this.#source === null) return;
    this.#reads++;
    for (let attempt = 1; ; attempt++) {
      const result = this.#take(this.#source);
      // An older record is whole, so another attempt would find it again.
      if (result === "ok" || result === "older" || attempt === CLOCK_READ_ATTEMPTS) return this.#ended(result);
      this.#retries++;
    }
  }

  #ended(result: Taken): void {
    if (result !== "ok" && this.#good !== null) this.#kept++;
  }

  #take(source: WordSource): Taken {
    copyRecord(source, this.#copy);
    const result = checkRecord(this.#copy);
    if (result === "sequence") this.#badSequence++;
    if (result === "checksum") this.#badChecksum++;
    if (result !== "ok") return result;
    const bytes = new Uint8Array(this.#copy.buffer);
    if (this.#good === null || bytes.some((byte, index) => byte !== this.#goodBytes[index])) {
      const record = decodeRecord(this.#copy);
      if (this.#good !== null && isOlder(record, this.#good)) return "older";
      this.#goodBytes = bytes.slice();
      this.#good = record;
    }
    this.#goodAt = this.#now();
    return result;
  }

  #announce(): void {
    const record = this.#good;
    if (record === null || record === this.#announced) return;
    this.#announced = record;
    for (const listener of [...this.#listeners]) {
      try {
        listener(record);
      } catch (error) {
        // One broken listener must not keep the others from the record; the error still surfaces as uncaught.
        queueMicrotask(() => {
          throw error;
        });
      }
    }
  }
}
