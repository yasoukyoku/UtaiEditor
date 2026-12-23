// SPDX-License-Identifier: GPL-3.0-or-later
// What the clock test page knows and does; ClockPage.tsx only draws it. The page has up to three sources of records: the
// one that the window's own reader reads, the record that the writer itself keeps in the shared buffer of shell A behind
// the copy of the shell, and a Tauri channel. The last two exist only in a diagnostic build of shell A, after a button.
import { ClockRecordReader } from "../../src/bridge/clockReader.ts";
import { isRecordMessage } from "../../src/bridge/clockRecord.ts";
import type { ShellWindow } from "../../src/bridge/connectShell.ts";
import type { UtaiShell } from "../../src/bridge/electronPort.ts";
import { ShellError } from "../../src/bridge/rpcClient.ts";
import { RECORD_BYTES } from "../../src/generated/protocol/clock.ts";
import { METHOD_TYPES } from "../../src/generated/protocol/methods.ts";
import type { RequestMethod } from "../../src/generated/protocol/methods.ts";
import type { JsonValue } from "../../src/generated/protocol/types.ts";
import { playheadFrame } from "../../src/playhead/playhead.ts";
import { Source } from "./source.ts";
import type { Reading } from "./source.ts";
import { pause, readForAWhile, Tally } from "./tally.ts";

/** Where the writer's own record begins in the shared buffer; the copy of the shell is before it. */
const MAPPED_OFFSET = RECORD_BYTES;
const STRESS_MS = 30_000;

// The contract does not name these two methods, so this page adds them to the table that its requests are checked with.
Object.assign(METHOD_TYPES, {
  "diag.clockMapping": ["jsonMap", "jsonMap"],
  "diag.clockChannel": ["jsonMap", "jsonMap"],
});

/** What Tauri gives a page. A channel calls back with each message, and once without one when it ends. */
interface TauriInternals {
  transformCallback(callback: (sent: { message?: unknown }) => void): number;
}

/** A button: its id, its text, and what it does. What that gives is the answer to the press. */
export type Button = readonly [id: string, label: string, run: () => string | Promise<string>];

const describe = (error: unknown) => (error instanceof ShellError ? error.message : String(error));

export class ClockProbe {
  readonly #shell: ShellWindow;
  readonly #tauri: TauriInternals | undefined;
  readonly #mappedReader = new ClockRecordReader();
  readonly #channelReader = new ClockRecordReader();
  readonly #clock: Source;
  readonly #mapped = new Source(this.#mappedReader);
  readonly #channel = new Source(this.#channelReader);
  /** Those that count the messages of shell B at the moment. */
  readonly #tallies = new Set<Tally>();
  readonly #answers = new Map<string, { press: number; text: string }>();
  readonly #gone: string[] = [];
  #sync = "not measured";
  #roundTripUs: number | null = null;
  #visibilityChanges = 0;
  #frames = 0;

  constructor(shell: ShellWindow) {
    const { utaiShell, __TAURI_INTERNALS__: tauri } = globalThis as {
      utaiShell?: UtaiShell;
      __TAURI_INTERNALS__?: TauriInternals;
    };
    this.#shell = shell;
    this.#tauri = tauri;
    this.#clock = new Source(shell.bridge.clock);
    utaiShell?.clock?.((record) => {
      this.#clock.message(record);
      if (isRecordMessage(record)) for (const tally of this.#tallies) tally.take(new DataView(record));
    });
    // The bridge measures the mapping by itself at the start, and this gives the result of the same measurement.
    shell.bridge.qpc.resync().then(
      ({ offsetQpc, rttUs }) => {
        this.#roundTripUs = rttUs;
        this.#sync = `offset ${offsetQpc}, round trip ${rttUs.toFixed(0)} us`;
      },
      (error: unknown) => {
        this.#sync = `failed: ${describe(error)}`;
      },
    );
    document.addEventListener("visibilitychange", () => this.#visibilityChanges++);
    // Whether a page hears that it goes away, only another window can show. Nothing promises that it is told.
    const others = new BroadcastChannel("utai-clock-page");
    others.addEventListener("message", ({ data }) => this.#gone.push(String(data)));
    addEventListener("pagehide", () => others.postMessage(shell.bridge.windowId));
    this.#nextFrame();
  }

  #nextFrame(): void {
    requestAnimationFrame(() => {
      this.#nextFrame();
      this.#frames++;
      const buffer = this.#shell.sharedClock?.buffer() ?? null;
      if (buffer === null) return;
      this.#clock.shared(buffer, 0);
      // Without a writer that has the buffer mapped, there is no second record, or its bytes are still 0.
      if (buffer.byteLength === RECORD_BYTES || new DataView(buffer).getUint32(MAPPED_OFFSET) === 0) return;
      this.#mapped.shared(buffer, MAPPED_OFFSET);
      this.#mappedReader.attach(buffer, MAPPED_OFFSET);
      this.#mappedReader.poll();
    });
  }

  readonly buttons: readonly Button[] = [
    ["open-window", "Open a window", () => this.#openWindow()],
    ["map", "Let the writer map the buffer", () => this.#ask("diag.clockMapping", {})],
    ["channel", "Open a channel", () => this.#openChannel()],
    ["stress-copy", "Stress the copy", () => this.#stressCopy()],
    ["stress-mapped", "Stress the mapped record", () => this.#stressMapped()],
    ["read", "Read", () => this.#read()],
    ["release", "Release the buffer", () => this.#release()],
    ["write-byte", "Write one byte", () => this.#writeByte()],
    ["reload", "Reload the page", () => this.#reload()],
  ];

  /**
   * Does what the button says, and calls `show` as soon as there is another answer. The answer has the number of the
   * press; a later press takes the place of one that waits.
   */
  async press([id, , run]: Button, show: () => void): Promise<void> {
    const press = (this.#answers.get(id)?.press ?? 0) + 1;
    const answer = (text: string) => {
      if (press < (this.#answers.get(id)?.press ?? 0)) return;
      this.#answers.set(id, { press, text });
      show();
    };
    answer("waiting");
    try {
      answer(await run());
    } catch (error) {
      answer(`failed: ${describe(error)}`);
    }
  }

  answer(id: string): string {
    const answer = this.#answers.get(id);
    return answer === undefined ? "none" : `${answer.press}: ${answer.text}`;
  }

  /** What the page says about itself. */
  readings(): Reading[] {
    const { bridge, kind, params } = this.#shell;
    return [
      ["window", "Window", `${bridge.windowId} ${kind} ${JSON.stringify(params)}`],
      ["sync", "Clock mapping", this.#sync],
      ["visibility", "Visibility", document.visibilityState],
      ["visibility-changes", "Changes of the visibility", `${this.#visibilityChanges}`],
      ["frames", "Animation frames", `${this.#frames}`],
      ["gone", "Windows that said that their page goes away", this.#gone.join(" ") || "none"],
    ];
  }

  /** The sources of records: the start of the ids of each, its title and its readings. */
  sources(): (readonly [id: string, title: string, readings: Reading[]])[] {
    return [
      ["clock", "The clock of the window", this.#clock.readings()],
      ["mapped", "The record that the writer mapped", this.#mapped.readings()],
      ["channel", "The channel", this.#channel.readings()],
    ];
  }

  /** The shared buffer as it is now; what comes later must ask again. */
  #buffer(): ArrayBuffer {
    const buffer = this.#shell.sharedClock?.buffer() ?? null;
    if (buffer === null) throw new Error("there is no shared buffer");
    return buffer;
  }

  async #ask(method: string, params: Record<string, JsonValue>): Promise<string> {
    return JSON.stringify(await this.#shell.bridge.request(method as RequestMethod, params as never));
  }

  async #openWindow(): Promise<string> {
    const { windows, windowId } = this.#shell.bridge;
    return (await windows.open({ kind: "clock", params: { from: windowId } })).windowId;
  }

  #openChannel(): Promise<string> {
    // Outside Tauri there is nothing to call back; the shell refuses the request anyway.
    const id = this.#tauri?.transformCallback(({ message }) => {
      if (message === undefined) return;
      this.#channel.message(message);
      if (message instanceof ArrayBuffer) this.#channelReader.accept(message);
    });
    return this.#ask("diag.clockChannel", { channel: `__CHANNEL__:${id ?? 0}` });
  }

  /** The shell gives a copy a number of its own, and the pattern has its number in the epoch too. */
  async #stressCopy(): Promise<string> {
    const tally = new Tally(({ epoch }) => epoch);
    if (this.#shell.sharedClock !== null) return this.#stress(tally, 0);
    this.#tallies.add(tally);
    await pause(STRESS_MS);
    this.#tallies.delete(tally);
    return `${tally}`;
  }

  #stressMapped(): Promise<string> {
    return this.#stress(new Tally(({ seqBegin }) => seqBegin), MAPPED_OFFSET);
  }

  async #stress(tally: Tally, offset: number): Promise<string> {
    await readForAWhile(tally, () => this.#buffer(), offset, STRESS_MS);
    return `${tally}`;
  }

  /** Everything from one record and one look at the counter, at the press. */
  #read(): string {
    const { clock, qpc } = this.#shell.bridge;
    const record = clock.latest();
    if (record === null) throw new Error("there is no record");
    if (this.#roundTripUs === null) throw new Error("the clock mapping is not measured");
    const counter = qpc.toQpc(performance.now());
    return (
      `anchorTimelineFrame ${record.anchorTimelineFrame}, anchorQpc ${record.anchorQpc}, ` +
      `qpcFrequency ${record.qpcFrequency}, rate ${record.rate}, counter ${counter}, ` +
      `playhead ${playheadFrame(record, counter)}, roundTripUs ${this.#roundTripUs.toFixed(0)}`
    );
  }

  #release(): string {
    const { byteLength } = this.#buffer();
    this.#shell.sharedClock?.release();
    return `released ${byteLength} bytes`;
  }

  /** The byte that is there already, so that a buffer that takes it stays right. A read-only one ends the renderer. */
  #writeByte(): string {
    const view = new DataView(this.#buffer());
    view.setUint8(0, view.getUint8(0));
    return "written";
  }

  #reload(): string {
    location.reload();
    return "asked for";
  }
}
