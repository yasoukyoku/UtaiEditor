// SPDX-License-Identifier: GPL-3.0-or-later
// The clock record in shell A (Tauri with WebView2, ADR-0003 item 7b): the shell posts a shared buffer, read-only, and
// keeps writing the newest record into its first bytes. A buffer that the page has released must not be read any more,
// and one that it does not release stays in memory, so this module holds one at most and is the only one to release it.
import type { ClockRecordReader } from "./clockReader.ts";

/** What window.chrome.webview gives with each shared buffer. */
export interface SharedBufferEvent {
  /** Says what the buffer is for: {"utai":"clock"}. */
  readonly additionalData: unknown;
  getBuffer(): ArrayBuffer;
}

/** window.chrome.webview, as far as this module uses it. */
export interface SharedBuffers {
  addEventListener(type: "sharedbufferreceived", listener: (event: SharedBufferEvent) => void): void;
  releaseBuffer(buffer: ArrayBuffer): void;
}

/** The window, as far as this module uses it. */
export type PageFrames = Pick<Window, "addEventListener" | "requestAnimationFrame" | "cancelAnimationFrame">;

export class WebView2Clock {
  readonly #webview: SharedBuffers;
  readonly #reader: ClockRecordReader;
  readonly #page: PageFrames;
  #buffer: ArrayBuffer | null = null;
  #frame = 0;

  constructor(webview: SharedBuffers, reader: ClockRecordReader, page: PageFrames = globalThis) {
    this.#webview = webview;
    this.#reader = reader;
    this.#page = page;
    webview.addEventListener("sharedbufferreceived", (event) => {
      if ((event.additionalData as { utai?: unknown } | null)?.utai !== "clock") return;
      this.release();
      this.#buffer = event.getBuffer();
      reader.attach(this.#buffer);
      this.#pollEachFrame();
    });
    page.addEventListener("pagehide", () => this.release());
  }

  /** The buffer that the reader reads now. Ask again before each use: it may have been released since. */
  buffer(): ArrayBuffer | null {
    return this.#buffer;
  }

  /** Lets go of the buffer. The reader keeps its last good record, and the next buffer of the shell starts it again. */
  release(): void {
    const buffer = this.#buffer;
    if (buffer === null) return;
    this.#buffer = null;
    this.#page.cancelAnimationFrame(this.#frame);
    this.#reader.detach();
    this.#webview.releaseBuffer(buffer);
  }

  #pollEachFrame(): void {
    this.#frame = this.#page.requestAnimationFrame(() => {
      // Asked for first, so that a listener of the reader that calls release() also ends this loop.
      this.#pollEachFrame();
      this.#reader.poll();
    });
  }
}
