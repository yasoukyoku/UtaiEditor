// SPDX-License-Identifier: GPL-3.0-or-later
// Connects this window to the shell it runs in. This is the only module that looks for a particular shell.
import type { ShellBridge } from "../generated/protocol/bridge.ts";
import { project } from "../generated/protocol/runtime.ts";
import type { ErrorObject, JsonValue } from "../generated/protocol/types.ts";
import { ClockRecordReader } from "./clockReader.ts";
import { electronPort } from "./electronPort.ts";
import type { UtaiShell } from "./electronPort.ts";
import type { ShellPort } from "./rpcClient.ts";
import { createShellBridge } from "./shellBridge.ts";
import { WebView2Clock } from "./webView2Clock.ts";
import type { SharedBuffers } from "./webView2Clock.ts";
import { WebView2Port } from "./webView2Port.ts";
import type { WebMessages } from "./webView2Port.ts";

export interface ShellWindow {
  readonly bridge: ShellBridge;
  /** What the window shows, and what the window that opened it passed on (shell.openWindow). */
  readonly kind: string;
  readonly params: Readonly<Record<string, JsonValue>>;
  /** The shared buffer behind `bridge.clock` in shell A, for the test page of the clock; null in shell B. */
  readonly sharedClock: WebView2Clock | null;
}

/** The shell writes these into the address of every window. */
export function readIdentity(query: string): { windowId: string; kind: string; params: Record<string, JsonValue> } {
  const values = new URLSearchParams(query);
  const windowId = values.get("window") ?? "";
  if (windowId === "") throw new Error("the address of this window has no window id");
  const params = JSON.parse(values.get("params") ?? "{}") as unknown;
  return { windowId, kind: values.get("kind") ?? "", params: project("jsonMap", params) as Record<string, JsonValue> };
}

/**
 * The way to the shell that this page runs in; null in a plain browser. The reader gets the clock records from here on,
 * before the first message to the shell: shell A posts its buffer in answer to that.
 */
function findShell(clock: ClockRecordReader): { port: ShellPort; sharedClock: WebView2Clock | null } | null {
  const { chrome, utaiShell } = globalThis as {
    chrome?: { webview?: WebMessages & SharedBuffers };
    utaiShell?: UtaiShell;
  };
  if (utaiShell !== undefined) {
    utaiShell.clock?.((record) => clock.accept(record));
    return { port: electronPort(utaiShell), sharedClock: null };
  }
  if (chrome?.webview === undefined) return null;
  return { port: new WebView2Port({ messages: chrome.webview }), sharedClock: new WebView2Clock(chrome.webview, clock) };
}

let connected: ShellWindow | null = null;

/**
 * The connection of this window; null in a plain browser, such as the development server's page. Every call returns the
 * same one, with the report of the first call: the shell takes a second connection for a reloaded page and drops the first.
 */
export function connectShell(
  report: (error: ErrorObject) => void = (error) => console.error(`${error.code}: ${error.englishDetail}`),
): ShellWindow | null {
  if (connected !== null) return connected;
  const clock = new ClockRecordReader();
  const shell = findShell(clock);
  if (shell === null) return null;
  const { windowId, kind, params } = readIdentity(location.search);
  const bridge = createShellBridge({ windowId, port: shell.port, clock, report });
  connected = { bridge, kind, params, sharedClock: shell.sharedClock };
  return connected;
}
