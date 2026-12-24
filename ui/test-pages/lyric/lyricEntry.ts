// SPDX-License-Identifier: GPL-3.0-or-later
// What the lyric test page counts, and what it sends to core. No React here, so that the tests run it without a browser.
//
// A person or a tool types a lyric with an input method, attempt after attempt. A commit is a track.set of the name, which
// holds the attempt's number and the text, so core's own log line (core.docCommitted, with op and clientSeq) shows each
// commit without its text: clientSeq is the attempt x 100 + the number of the commit within its attempt, from 1.
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import type { DocCommand } from "../../src/generated/protocol/types.ts";
import { ShellError } from "../../src/bridge/rpcClient.ts";

export interface KeyDown {
  /** Which key down this is since the page was loaded, wherever the focus was. */
  readonly count: number;
  readonly code: string;
  readonly key: string;
  readonly keyCode: number;
  readonly isComposing: boolean;
  readonly altKey: boolean;
  /** Whether the lyric field had the focus. */
  readonly inField: boolean;
}

export interface LyricView {
  /** From 1. The four counts below are those of this attempt. */
  readonly attempt: number;
  readonly compositionsStarted: number;
  readonly compositionsEnded: number;
  readonly commits: number;
  /** Key downs with the code 229, which an input method has taken. */
  readonly processKeys: number;
  /** What the field holds, a composition that runs included. */
  readonly text: string;
  readonly lastKey: KeyDown | null;
  /** Why the last request that failed did. */
  readonly failure: string;
}

const NEW_ATTEMPT = { compositionsStarted: 0, compositionsEnded: 0, commits: 0, processKeys: 0, text: "" };
export const START: LyricView = { attempt: 1, ...NEW_ATTEMPT, lastKey: null, failure: "none" };

/** The view as JSON in ASCII alone, so that a program which logs what it reads writes no kana or Han. */
export const asJson = (view: LyricView): string =>
  JSON.stringify(view).replace(/[^ -~]/g, (unit) => `\\u${unit.charCodeAt(0).toString(16).padStart(4, "0")}`);

type Bridge = Pick<ShellBridge, "request" | "onNotification">;

export class LyricEntry {
  readonly #bridge: Bridge;
  readonly #commits: (event: KeyboardEvent) => boolean;
  readonly #show: (view: LyricView) => void;
  /** The page's own track, whose name the commits set; core starts with a document without tracks. */
  #track: Promise<string>;
  /** Ends the page's interest in the document. */
  readonly close: () => void;
  #view = START;

  /** `commits` decides on the browser's own event whether a key down in the field commits the lyric. */
  constructor(
    bridge: Bridge,
    commits: (event: KeyboardEvent) => boolean,
    show: (view: LyricView) => void,
  ) {
    this.#bridge = bridge;
    this.#commits = commits;
    this.#show = show;
    // The track goes with its document: the tool that starts the application puts another one in its place. Listening
    // comes first, so that no change after the track was added is missed.
    this.close = bridge.onNotification("doc.changed", ({ refetch }) => {
      if (refetch === true) this.#track = this.#addTrack();
    });
    this.#track = this.#addTrack();
  }

  /** `field` is the lyric field if it has the focus. */
  keyDown(event: KeyboardEvent, field: { value: string } | null): void {
    const { code, key, keyCode, isComposing, altKey } = event;
    const taken = keyCode === 229;
    const count = (this.#view.lastKey?.count ?? 0) + 1;
    this.#change({
      processKeys: this.#view.processKeys + (taken ? 1 : 0),
      lastKey: { count, code, key, keyCode, isComposing, altKey, inField: field !== null },
    });
    if (field === null) return;
    if (this.#commits(event)) {
      this.#commit(field.value);
    } else if (key === "Escape" && !(isComposing || taken)) {
      // During a composition the key belongs to the input method.
      field.value = "";
      this.#change({ attempt: this.#view.attempt + 1, ...NEW_ATTEMPT });
    }
  }

  compositionStarted(): void {
    this.#change({ compositionsStarted: this.#view.compositionsStarted + 1 });
  }

  compositionEnded(): void {
    this.#change({ compositionsEnded: this.#view.compositionsEnded + 1 });
  }

  textChanged(text: string): void {
    this.#change({ text });
  }

  #addTrack(): Promise<string> {
    const targetId = crypto.randomUUID();
    const command = { op: "track.add", targetId, fields: { name: "Lyric", kind: "vocal" } };
    const track = this.#apply(0, command).then(() => targetId);
    track.catch(this.#failed);
    return track;
  }

  #commit(text: string): void {
    const { attempt } = this.#view;
    const commits = this.#view.commits + 1;
    this.#change({ commits });
    this.#track
      .then((targetId) =>
        this.#apply(attempt * 100 + commits, { op: "track.set", targetId, fields: { name: `${attempt}:${text}` } }),
      )
      .catch(this.#failed);
  }

  #apply(clientSeq: number, command: DocCommand) {
    return this.#bridge.request("doc.apply", { clientSeq, command });
  }

  readonly #failed = (error: unknown) =>
    this.#change({ failure: error instanceof ShellError ? error.message : String(error) });

  #change(changes: Partial<LyricView>): void {
    this.#view = { ...this.#view, ...changes };
    this.#show(this.#view);
  }
}
