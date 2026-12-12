// SPDX-License-Identifier: GPL-3.0-or-later
// The message port of shell A (Tauri with WebView2). Messages to the shell are POST requests to the page's own origin,
// which the shell serves itself; messages from the shell are WebView2 web messages. Tauri's own invoke is not used: after
// one failed request it falls back for good, with only a console warning, to a path that turns bytes into arrays of
// numbers, and concurrent requests have no order.
//
// The order is kept by having one request under way at a time; messages that arrive meanwhile travel together in the
// next one, a line each. A request can fail without a fault of the shell: WebView2 158 does not hand the request that
// follows a blocked window.open to the shell but sends it to the network, where it fails, because the shell keeps the
// engine off the network. In general the page cannot tell whether the shell has seen a failed request. So each batch has
// a number and is sent again under the same number, and the shell acknowledges a number it has already handled without
// handling it again.
import { MAX_MESSAGE_BYTES } from "../generated/protocol/constants.ts";
import type { ShellPort } from "./rpcClient.ts";

/** window.chrome.webview, as far as this module uses it. */
export interface WebMessages {
  addEventListener(type: "message", listener: (event: { readonly data: unknown }) => void): void;
}

export interface WebView2PortOptions {
  readonly messages: WebMessages;
  readonly fetch?: typeof fetch;
  /** Identifies this page load, so that the shell starts counting batches anew after a reload. */
  readonly pageId?: string;
  readonly wait?: (ms: number) => Promise<void>;
}

interface Queued {
  readonly message: string;
  readonly signal: AbortSignal | undefined;
  readonly done: () => void;
  readonly failed: (error: unknown) => void;
}

export const RPC_PATH = "/.rpc";
export const PAGE_HEADER = "x-utai-page";
export const BATCH_HEADER = "x-utai-batch";
/** Waits before the second and every further attempt to send a batch. */
export const RETRY_DELAYS_MS: readonly number[] = [0, 20, 100, 500];

export class WebView2Port implements ShellPort {
  readonly #messages: WebMessages;
  readonly #fetch: typeof fetch;
  readonly #pageId: string;
  readonly #wait: (ms: number) => Promise<void>;
  #queue: Queued[] = [];
  #sending = false;
  #batch = 0;

  constructor(options: WebView2PortOptions) {
    this.#messages = options.messages;
    this.#fetch = options.fetch ?? ((input, init) => fetch(input, init));
    this.#pageId = options.pageId ?? crypto.randomUUID();
    this.#wait = options.wait ?? ((ms) => new Promise((resolve) => setTimeout(resolve, ms)));
  }

  receive(deliver: (message: string) => void): void {
    this.#messages.addEventListener("message", (event) => {
      if (typeof event.data === "string") deliver(event.data);
    });
  }

  send(message: string, signal?: AbortSignal): Promise<void> {
    return new Promise((done, failed) => {
      this.#queue.push({ message, signal, done, failed });
      if (!this.#sending) void this.#drain();
    });
  }

  async #drain(): Promise<void> {
    this.#sending = true;
    for (let batch = this.#take(); batch.length > 0; batch = this.#take()) {
      try {
        await this.#post(batch.map(({ message }) => message).join("\n"));
        for (const { done } of batch) done();
      } catch (error) {
        for (const { failed } of batch) failed(error);
      }
    }
    this.#sending = false;
  }

  /**
   * The longest run of queued messages within the size limit, and at least one if there is any. Withdrawn messages are
   * dropped. JSON text has no raw newline.
   */
  #take(): Queued[] {
    this.#queue = this.#queue.filter(({ signal, failed }) => {
      if (signal?.aborted === true) failed(signal.reason);
      return signal?.aborted !== true;
    });
    let count = 0;
    let length = 0;
    // UTF-16 length is a lower bound of the size in bytes; this only keeps batches from growing without bound.
    for (const { message } of this.#queue) {
      length += message.length + 1;
      if (count > 0 && length > MAX_MESSAGE_BYTES) break;
      count++;
    }
    return this.#queue.splice(0, count);
  }

  async #post(body: string): Promise<void> {
    const headers = { [PAGE_HEADER]: this.#pageId, [BATCH_HEADER]: String(++this.#batch) };
    for (let attempt = 0; ; attempt++) {
      let response: Response;
      try {
        response = await this.#fetch(RPC_PATH, { method: "POST", headers, body });
      } catch (error) {
        const delay = RETRY_DELAYS_MS[attempt];
        if (delay === undefined) throw error;
        await this.#wait(delay);
        continue;
      }
      // The shell has answered: it took the batch, or it refuses it and would refuse it again.
      if (response.status !== 204) throw new Error(`the shell refused a batch with status ${response.status}`);
      return;
    }
  }
}
