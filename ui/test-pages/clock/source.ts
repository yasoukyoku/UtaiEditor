// SPDX-License-Identifier: GPL-3.0-or-later
// One source of clock records as the page shows it: what its reader made of it, and beside that what the page itself saw
// in it. The reader never goes back to an older record, so only the second part can tell that a shell gave one.
import { isOlder } from "../../src/bridge/clockReader.ts";
import { checkRecord, copyRecord, decodeRecord, isRecordMessage } from "../../src/bridge/clockRecord.ts";
import type { ClockRecord } from "../../src/bridge/clockRecord.ts";
import type { ClockReader } from "../../src/generated/protocol/bridge.ts";
import { RECORD_BYTES } from "../../src/generated/protocol/clock.ts";

/** A reading of the page: the end of its id, what it is called, and its text. */
export type Reading = readonly [id: string, label: string, text: string];

/** The type of a value and its length, such as "ArrayBuffer 128". */
const kindOf = (value: unknown): string => {
  const { byteLength, length } = Object(value) as { byteLength?: number; length?: number };
  return `${Object.prototype.toString.call(value).slice(8, -1)} ${byteLength ?? length ?? "without a length"}`;
};

export class Source {
  readonly #reader: ClockReader;
  readonly #copy = new DataView(new ArrayBuffer(RECORD_BYTES));
  #records = 0;
  #last: ClockRecord | null = null;
  #seen: ClockRecord | null = null;
  #stepsBack = 0;
  /** The shared buffer that was read last. It is kept after its release: its length is then 0. */
  #buffer: ArrayBuffer | null = null;
  /** How many messages of each type and length came. */
  readonly #messages = new Map<string, number>();

  constructor(reader: ClockReader) {
    this.#reader = reader;
    reader.onChange((record) => {
      this.#records++;
      this.#last = record;
    });
  }

  /** Looks into the shared buffer, which must not have been released. */
  shared(buffer: ArrayBuffer, offset: number): void {
    this.#buffer = buffer;
    this.#look(new DataView(buffer, offset, RECORD_BYTES));
  }

  message(value: unknown): void {
    const kind = kindOf(value);
    this.#messages.set(kind, (this.#messages.get(kind) ?? 0) + 1);
    if (isRecordMessage(value)) this.#look(new DataView(value));
  }

  #look(source: DataView): void {
    copyRecord(source, this.#copy);
    if (checkRecord(this.#copy) !== "ok") return;
    const record = decodeRecord(this.#copy);
    if (this.#seen !== null && isOlder(record, this.#seen)) this.#stepsBack++;
    this.#seen = record;
  }

  readings(): Reading[] {
    const stats = this.#reader.stats();
    const messages = [...this.#messages].map(([kind, count]) => `${kind}: ${count}`).join(", ");
    return [
      ["records", "Different records", `${this.#records}`],
      ["last", "Last record", this.#last === null ? "none" : `sequence ${this.#last.seqBegin}, epoch ${this.#last.epoch}`],
      ["steps-back", "Steps back within an epoch", `${this.#stepsBack}`],
      ["reads", "Reads", `${stats.reads}`],
      ["retries", "Retries", `${stats.retries}`],
      ["bad-sequence", "Attempts with a wrong sequence", `${stats.badSequence}`],
      ["bad-checksum", "Attempts with a wrong checksum", `${stats.badChecksum}`],
      ["kept", "Reads that kept the last record", `${stats.kept}`],
      ["last-good-age", "Time since the last good read", `${stats.lastGoodAgeMs.toFixed(0)} ms`],
      ["values", "Values by type and length", this.#buffer === null ? messages || "none" : kindOf(this.#buffer)],
    ];
  }
}
