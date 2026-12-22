// SPDX-License-Identifier: GPL-3.0-or-later
// What a page shows of the log files, which it reads through core (docs/dev/logs.md, "Reading"): the chains of the log
// folder, and the lines of one chain. A chain opens at its end; earlier lines come on request, file by file down to the
// first one; new lines come while the page follows and is visible, once a second at the end of a file. A file that the
// ring of its log deleted before the page came to it is passed over, and the line after the gap says so. Core takes one
// log request of a connection at a time, and all windows of a shell share one connection, so the page sends its requests
// one after another. No React here, so that the tests run it without a browser.
//
// The page marks a gap by one rule, whichever way it came to the lines: the first line of a file whose index is not
// next to that of the file of the line before it, or, at the start of the chain, of a file other than the first one.
// Besides, a file that went before the page had read all of it leaves a gap that the indexes do not show, at the line
// that came after it.
import type { ShellBridge } from "../generated/protocol/bridge.ts";
import { LOG_READ_MAX_BYTES } from "../generated/protocol/constants.ts";
import type { errorCodes } from "../generated/error-codes.ts";
import type { ErrorObject, LogRead, LogReadResult, LogSource, LogSources } from "../generated/protocol/types.ts";
import { ShellError } from "./rpcClient.ts";

/** The most lines that a page holds. What comes at one end pushes as many lines out at the other. */
export const MAX_LINES = 2000;
/**
 * The most bytes of text that a page holds, as a string of JavaScript keeps it, two for each UTF-16 unit; more pushes lines
 * out as MAX_LINES does. Core gives lines of up to 256 KiB, so 2,000 of them could fill half a gigabyte without this.
 */
export const MAX_TEXT_BYTES = 8 * 1024 * 1024;
/** The most characters of a line that is not an event in its name; the reading of the chosen line has all of it. */
const NAME_CHARACTERS = 80;
/** How long a page that follows a file waits once it has read to the end, or after a read that failed. */
export const FOLLOW_MS = 1000;
/** A file that is gone or cannot be opened. */
const CANNOT_READ: keyof typeof errorCodes = "STORAGE_CANNOT_READ";
/** The OS error with which core reports a file that is gone. */
const FILE_NOT_FOUND = 2;

export interface LogLine {
  /** Unique within the page. */
  readonly key: number;
  /** The name of the file that holds the line. */
  readonly file: string;
  readonly text: string;
  /** The columns of a line of a chain of events, made once when the line comes; null for any other line. */
  readonly columns: Columns | null;
  /** A short name: time, level and event, or the start of a line that is not an event. */
  readonly name: string;
  /** Lines of the chain right before this one are gone: the ring of the log deleted them. */
  readonly gap: boolean;
}

export interface LogView {
  /** The answer of the last `log.sources`. */
  readonly sources: LogSources | null;
  /** The chain that is open. */
  readonly chain: LogSource | null;
  readonly lines: readonly LogLine[];
  /** Whether there is more before the first line: false at the start of the first file of the chain. */
  readonly earlier: boolean;
  /** Lines that left the page for the limit of MAX_LINES since the chain was opened. */
  readonly dropped: number;
  readonly following: boolean;
  /** The page follows, but waits until the focus leaves the lines: the next ones would push out the line that has it. */
  readonly paused: boolean;
  /** Bytes behind the last line without a line end yet, at the last read at the end. A page shows them if they stay. */
  readonly unfinishedBytes: number;
  /** Steps of the page that wait for their turn or run; the page has settled when there are none. */
  readonly steps: number;
  /** The last request that failed. A read that succeeds ends it, and so does the next step of the user. */
  readonly failure: ErrorObject | null;
}

export const EMPTY: LogView = {
  sources: null,
  chain: null,
  lines: [],
  earlier: false,
  dropped: 0,
  following: false,
  paused: false,
  unfinishedBytes: 0,
  steps: 0,
  failure: null,
};

/**
 * Where the lines of one answer stand in their file: from `start` to `next`. A file is only ever appended to, so these
 * bytes hold the same lines whenever they are read again, in either direction.
 */
interface Span {
  readonly file: string;
  readonly start: number;
  readonly next: number;
  readonly count: number;
}

interface Held extends LogLine {
  readonly span: Span;
  /** The place of the line among the `count` lines of its span. */
  readonly index: number;
  /** The file before the line went before the page had read all of it. */
  readonly lost: boolean;
}

/** The lines before `before` (without it: before the end) in `file`, of which the last `skip` are on the page. */
interface Back {
  readonly file: string;
  readonly before?: number;
  readonly skip: number;
}

/** The lines from `from` on in `file`, of which the first `skip` are on the page; `lost` if the file before went early. */
interface Ahead {
  readonly file: string;
  readonly from: number;
  readonly skip: number;
  readonly lost: boolean;
}

/** The files of a chain next to one that is gone, as far as they are there. */
interface Near {
  readonly lower?: string;
  readonly higher?: string;
}

/** Earlier lines of a file whose answer reached its start are in the next lower file of the chain, if there is one. */
const backFrom = (file: string, answer: LogReadResult): Back | null =>
  answer.startOffset > 0
    ? { file, before: answer.startOffset, skip: 0 }
    : answer.previous === undefined
      ? null
      : { file: answer.previous, skip: 0 };

/** Core names `next` only with `eof`, when it has read the file to its end; it looked for the later file first. */
const aheadFrom = (file: string, answer: LogReadResult, skip: number, lost: boolean): Ahead =>
  answer.next !== undefined
    ? { file: answer.next, from: 0, skip: 0, lost: false }
    : { file, from: answer.nextOffset, skip, lost };

const failed = (result: LogReadResult | ErrorObject): result is ErrorObject => !("lines" in result);
const isGone = (error: ErrorObject) => error.code === CANNOT_READ && error.params.os_error === FILE_NOT_FOUND;
const sameChain = (one: LogSource, other: LogSource) =>
  one.run === other.run && one.instance === other.instance && one.kind === other.kind;
/** The index of a file in its chain, from its name (docs/dev/logs.md, "Files"). */
const indexOf = (name: string) => Number(/\.(\d+)\.(?:jsonl|log)$/.exec(name)?.[1] ?? Number.NaN);
/** The bytes of a text as a string of JavaScript keeps it. */
const textBytes = (line: LogLine) => 2 * line.text.length;

/** Whether lines of the chain right before `line` are gone, by the index of its file and that of the line before it. */
function skipsFiles(line: Held, before: Held | undefined, earlier: boolean): boolean {
  if (before === undefined) return !earlier && indexOf(line.file) !== 0;
  return before.file !== line.file && Math.abs(indexOf(line.file) - indexOf(before.file)) !== 1;
}

/** How many lines must go at the start, or else at the end, so that the rest is within MAX_LINES and MAX_TEXT_BYTES. */
function excess(lines: readonly Held[], atStart: boolean): number {
  let bytes = lines.reduce((sum, line) => sum + textBytes(line), 0);
  let dropped = 0;
  while (lines.length - dropped > 1 && (lines.length - dropped > MAX_LINES || bytes > MAX_TEXT_BYTES)) {
    const line = lines[atStart ? dropped : lines.length - 1 - dropped];
    bytes -= line === undefined ? 0 : textBytes(line);
    dropped++;
  }
  return dropped;
}

/** A short name for a line: time, level and event, or the start of a line that is not an event. */
function nameOf(text: string, columns: Columns | null): string {
  if (columns !== null) return `${columns.time} ${columns.level} ${columns.event}`;
  if (text.length <= NAME_CHARACTERS) return text;
  // Without half of a surrogate pair.
  return `${text.slice(0, NAME_CHARACTERS).replace(/[\uD800-\uDBFF]$/u, "")} ...`;
}

export class LogFollower {
  readonly #bridge: Pick<ShellBridge, "request">;
  readonly #show: (view: LogView) => void;
  #view = EMPTY;
  #lines: Held[] = [];
  #back: Back | null = null;
  #ahead: Ahead | null = null;
  /** A chain whose first read failed for another reason than a file that cannot be read: a page that follows tries again. */
  #retry: LogSource | null = null;
  /** Counts the chains that were opened; a step for another chain than the open one does nothing. */
  #chain = 0;
  #key = 0;
  #queue: Promise<void> = Promise.resolve();
  #visible = true;
  #followQueued = false;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #stopped = false;
  /** The key of the line that has the focus. */
  #focused: number | null = null;

  /** `show` is told every change of the view until `stop`. */
  constructor(bridge: Pick<ShellBridge, "request">, show: (view: LogView) => void) {
    this.#bridge = bridge;
    this.#show = show;
  }

  /** Lists the chains of the log folder. */
  list(): void {
    this.#update({ failure: null });
    this.#enqueue(async () => {
      await this.#list();
    }, false);
  }

  /** Shows the end of a chain. Its newest file as the listing named it is read first; a later one is followed from there. */
  open(chain: LogSource): void {
    this.#chain++;
    this.#lines = [];
    this.#back = null;
    this.#ahead = null;
    this.#retry = null;
    this.#followQueued = false;
    this.#cancelTimer();
    this.#update({ chain, lines: [], earlier: false, dropped: 0, paused: false, unfinishedBytes: 0, failure: null });
    this.#enqueue(() => this.#first(chain));
  }

  /**
   * The line that has the focus, or null when the focus is not on a line. A page that follows does not push that line
   * out: it pauses instead, and goes on once the focus has left the lines.
   */
  focus(key: number | null): void {
    this.#focused = key;
    if (key === null && this.#view.paused) {
      this.#update({ paused: false });
      this.#queueFollow();
    }
  }

  /** Shows the lines before the first one, as many as one answer brings. */
  earlier(): void {
    this.#update({ failure: null });
    this.#enqueue(async () => {
      const chain = this.#chain;
      for (let back = this.#back; back !== null; back = this.#back) {
        const { file, before, skip } = back;
        const answer = await this.#read({ source: file, beforeOffset: before, maxBytes: LOG_READ_MAX_BYTES });
        if (answer === null) return;
        if (failed(answer)) {
          if (!isGone(answer)) return;
          // The ring of the log deleted the file: the walk goes on at the end of the next lower file that is there.
          const near = await this.#nearest(file);
          if (near === null || chain !== this.#chain) return;
          // The page may have had part of the file; what it had not read of it is gone.
          if (before !== undefined) this.#markLost();
          this.#back = near.lower === undefined ? null : { file: near.lower, skip: 0 };
          continue;
        }
        const fresh = answer.lines.length - skip;
        this.#back = backFrom(file, answer);
        if (fresh <= 0) {
          // All of it is on the page already: the page lost its first lines to the limit and finds them again.
          if (this.#back !== null && answer.startOffset > 0) this.#back = { ...this.#back, skip: -fresh };
          continue;
        }
        this.#prepend(this.#spanOf(file, answer, 0, false).slice(0, fresh));
        return;
      }
      this.#setLines(this.#lines);
    });
  }

  /** Follows the chain: reads on at once, and once a second at its end while the page is visible. */
  follow(on: boolean): void {
    this.#update({ following: on, paused: false, ...(on ? { failure: null } : {}) });
    if (on) this.#queueFollow();
    else this.#cancelTimer();
  }

  /** A page that is hidden asks nothing; when it is shown again it reads on at once. */
  visible(on: boolean): void {
    this.#visible = on;
    if (on) this.#queueFollow();
    else this.#cancelTimer();
  }

  stop(): void {
    this.#stopped = true;
    this.#cancelTimer();
  }

  #update(change: Partial<LogView>): void {
    this.#view = { ...this.#view, ...change };
    if (!this.#stopped) this.#show(this.#view);
  }

  /** Runs a step after all earlier ones. A step for a chain that is no longer open does nothing. */
  #enqueue(step: () => Promise<void>, forChain = true): void {
    const chain = this.#chain;
    this.#update({ steps: this.#view.steps + 1 });
    this.#queue = this.#queue
      .then(() => (this.#stopped || (forChain && chain !== this.#chain) ? undefined : step()))
      .catch((error: unknown) =>
        queueMicrotask(() => {
          throw error;
        }),
      )
      .finally(() => this.#update({ steps: this.#view.steps - 1 }));
  }

  /** The listing, which the view then shows, or null after a failure, which the view shows. */
  async #list(): Promise<LogSources | null> {
    try {
      const sources = await this.#bridge.request("log.sources", {});
      this.#update({ sources });
      return sources;
    } catch (error) {
      if (!(error instanceof ShellError)) throw error;
      this.#update({ failure: error.error });
      return null;
    }
  }

  /** The answer, or the failure, which the view then shows; null when another chain was opened meanwhile. */
  async #read(params: LogRead): Promise<LogReadResult | ErrorObject | null> {
    const chain = this.#chain;
    try {
      const answer = await this.#bridge.request("log.read", params);
      if (chain !== this.#chain || this.#stopped) return null;
      this.#update({ failure: null });
      return answer;
    } catch (error) {
      if (!(error instanceof ShellError)) throw error;
      if (chain !== this.#chain || this.#stopped) return null;
      this.#update({ failure: error.error });
      return error.error;
    }
  }

  /** Reads the end of the newest file of a chain as the listing named it. */
  async #first(chain: LogSource): Promise<void> {
    this.#retry = null;
    const answer = await this.#read({ source: chain.source, maxBytes: LOG_READ_MAX_BYTES });
    if (answer === null) return;
    if (failed(answer)) {
      // The file went with its run, or with the oldest of its chain: the listing tells what is there now. After another
      // failure, such as the request of another window of the shell, a page that follows tries again.
      if (answer.code === CANNOT_READ) {
        await this.#list();
      } else {
        this.#retry = chain;
        this.#wait();
      }
      return;
    }
    this.#back = backFrom(chain.source, answer);
    this.#ahead = aheadFrom(chain.source, answer, 0, false);
    this.#append(this.#spanOf(chain.source, answer, 0, false));
    this.#update({ unfinishedBytes: answer.unfinishedBytes });
    this.#afterRead(answer);
  }

  /**
   * The files of the open chain next to `gone`, which is gone. The listing names the file of the chain with the highest
   * index; from there each answer names the next lower file that is there, of which the ring of a log keeps few. Null
   * after a failure, which the view shows, or when the chain is no longer listed.
   */
  async #nearest(gone: string): Promise<Near | null> {
    const open = this.#view.chain;
    const sources = await this.#list();
    const listed = sources?.sources.find((source) => open !== null && sameChain(source, open));
    if (listed === undefined) return null;
    const index = indexOf(gone);
    let higher: string | undefined;
    for (let file: string | undefined = listed.source; file !== undefined; ) {
      if (indexOf(file) < index) return { lower: file, higher };
      if (indexOf(file) > index) higher = file;
      // No line, only the neighbours.
      const answer = await this.#read({ source: file, beforeOffset: 0, maxBytes: 0 });
      if (answer === null || failed(answer)) return null;
      file = answer.previous;
    }
    return { higher };
  }

  /** What the page had not read of the file before its first line is gone. */
  #markLost(): void {
    const [first, ...rest] = this.#lines;
    if (first === undefined || first.lost) return;
    this.#setLines([{ ...first, lost: true }, ...rest]);
  }

  /** The lines of the page, with their gaps marked, and what else changes with them. */
  #setLines(lines: Held[], change: Partial<LogView> = {}): void {
    const earlier = this.#back !== null;
    this.#lines = lines.map((line, n) => {
      const gap = line.lost || skipsFiles(line, lines[n - 1], earlier);
      return gap === line.gap ? line : { ...line, gap };
    });
    this.#update({ ...change, lines: this.#lines, earlier });
  }

  /** The lines of an answer from `from` on, each with its columns and name. */
  #spanOf(file: string, answer: LogReadResult, from: number, lost: boolean): Held[] {
    const span = { file, start: answer.startOffset, next: answer.nextOffset, count: answer.lines.length };
    const events = this.#view.chain?.kind === "events";
    return answer.lines.slice(from).map((text, offset) => {
      const columns = events ? columnsOf(text) : null;
      const name = nameOf(text, columns);
      const first = lost && offset === 0;
      return { key: this.#key++, file, text, columns, name, gap: first, lost: first, span, index: from + offset };
    });
  }

  /** New lines at the end; the first ones go if there are too many, and Earlier finds them again. */
  #append(fresh: Held[]): void {
    const lines = [...this.#lines, ...fresh];
    const dropped = excess(lines, true);
    const kept = lines.slice(dropped);
    const first = kept[0];
    if (dropped > 0 && first !== undefined) {
      this.#back = { file: first.span.file, before: first.span.next, skip: first.span.count - first.index };
    }
    this.#setLines(kept, { dropped: this.#view.dropped + dropped });
  }

  /** Earlier lines at the start; the last ones go if there are too many, and the page no longer follows. */
  #prepend(fresh: Held[]): void {
    const lines = [...fresh, ...this.#lines];
    const dropped = excess(lines, false);
    const kept = lines.slice(0, lines.length - dropped);
    const last = kept.at(-1);
    if (dropped > 0 && last !== undefined) {
      this.#ahead = { file: last.span.file, from: last.span.start, skip: last.index + 1, lost: false };
      this.#cancelTimer();
    }
    this.#setLines(kept, {
      dropped: this.#view.dropped + dropped,
      ...(dropped > 0 ? { following: false, paused: false, unfinishedBytes: 0 } : {}),
    });
  }

  /** Whether lines at the end would push out the line that has the focus. */
  #pushesOutFocus(fresh: readonly Held[]): boolean {
    const at = this.#lines.findIndex((line) => line.key === this.#focused);
    return at >= 0 && excess([...this.#lines, ...fresh], true) > at;
  }

  /** Reads on at once while there is more, else waits; only while the page follows and is visible. */
  #afterRead(answer: LogReadResult): void {
    if (!answer.eof || answer.next !== undefined) this.#queueFollow();
    else this.#wait();
  }

  /** Looks again a second later, if the page still follows and is visible then. */
  #wait(): void {
    this.#cancelTimer();
    if (!this.#view.following) return;
    this.#timer = setTimeout(() => {
      this.#timer = undefined;
      this.#queueFollow();
    }, FOLLOW_MS);
  }

  #cancelTimer(): void {
    clearTimeout(this.#timer);
    this.#timer = undefined;
  }

  #queueFollow(): void {
    if (!this.#view.following || this.#view.paused || !this.#visible || this.#stopped || this.#followQueued) return;
    if (this.#ahead === null && this.#retry === null) return;
    this.#cancelTimer();
    this.#followQueued = true;
    this.#enqueue(async () => {
      const [ahead, retry] = [this.#ahead, this.#retry];
      // The page may have been hidden or stopped following while the step waited for its turn.
      if (!this.#view.following || this.#view.paused || !this.#visible || (ahead === null && retry === null)) {
        this.#followQueued = false;
        return;
      }
      if (ahead === null) {
        this.#followQueued = false;
        if (retry !== null) await this.#first(retry);
        return;
      }
      const chain = this.#chain;
      const answer = await this.#read({ source: ahead.file, fromOffset: ahead.from, maxBytes: LOG_READ_MAX_BYTES });
      if (chain !== this.#chain) return;
      this.#followQueued = false;
      if (answer === null) return;
      if (failed(answer)) {
        if (isGone(answer)) await this.#passOver(ahead.file);
        else this.#wait();
        return;
      }
      const skip = Math.min(ahead.skip, answer.lines.length);
      const fresh = this.#spanOf(ahead.file, answer, skip, ahead.lost);
      if (this.#pushesOutFocus(fresh)) {
        // The same lines come again once the focus has left the lines: a file is only appended to.
        this.#update({ paused: true });
        return;
      }
      this.#ahead = aheadFrom(ahead.file, answer, ahead.skip - skip, ahead.lost && fresh.length === 0);
      this.#append(fresh);
      this.#update({ unfinishedBytes: answer.unfinishedBytes });
      this.#afterRead(answer);
    });
  }

  /** Follows on after `gone`, which the ring of its log deleted: in the next file of the chain that is there. */
  async #passOver(gone: string): Promise<void> {
    const chain = this.#chain;
    const near = await this.#nearest(gone);
    if (chain !== this.#chain) return;
    if (near?.higher === undefined) {
      // Nothing later is there yet, or a failure that the view shows: the page looks again.
      this.#wait();
      return;
    }
    this.#ahead = { file: near.higher, from: 0, skip: 0, lost: true };
    this.#queueFollow();
  }
}

/** The chains of a listing by run, in the order of the listing: the run that is going first, then the newest. */
export function runsOf({ run, sources }: LogSources): { run: string; current: boolean; chains: LogSource[] }[] {
  const runs = new Map<string, LogSource[]>();
  for (const source of sources) runs.set(source.run, [...(runs.get(source.run) ?? []), source]);
  return [...runs].map(([name, chains]) => ({ run: name, current: name === run, chains }));
}

export interface Columns {
  readonly time: string;
  readonly level: string;
  readonly role: string;
  readonly event: string;
  readonly message: string;
}

/** The columns of a line of events, or null for a line that is not one, such as a cut or broken line: it is shown raw. */
export function columnsOf(text: string): Columns | null {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof value !== "object" || value === null || Array.isArray(value)) return null;
  const { t, lvl, role = "", evt, msg = "" } = value as Record<string, unknown>;
  const isText = (each: unknown): each is string => typeof each === "string";
  if (!isText(t) || !isText(lvl) || !isText(role) || !isText(evt) || !isText(msg)) return null;
  return { time: t, level: lvl, role, event: evt, message: msg };
}
