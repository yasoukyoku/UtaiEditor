// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { pageShell } from "../src/plain/pageShell.ts";
import type { PageIpc } from "../src/plain/pageShell.ts";

const PAGE = "5f0c6a52-2d4e-4f7b-9a43-0d2b8f61c7e9";

type Listener = (event: unknown, ...sent: never[]) => void;

/** An ipcRenderer whose main answers each message with `answer`, and through which main can send to the page. */
function ipcOf(answer: () => Promise<unknown>) {
  const invoked: [string, string, string][] = [];
  const listeners: [string, Listener][] = [];
  const ipc: PageIpc = {
    invoke: (channel, page, message) => {
      invoked.push([channel, page, message]);
      return answer();
    },
    on: (channel: string, listener: Listener) => listeners.push([channel, listener]),
  };
  const send = (channel: "utai" | "utai-clock", ...sent: unknown[]) => {
    for (const [each, listener] of listeners) if (each === channel) listener({}, ...(sent as never[]));
  };
  return { ipc, invoked, post: (to: string, message: string) => send("utai", to, message), send };
}
const never = () => new Promise<never>(() => {});
const range = (count: number) => Array.from({ length: count }, (_, index) => String(index));

test("the messages of a load go through the brake, each with the id of that load", () => {
  const { ipc, invoked } = ipcOf(never);
  const shell = pageShell(ipc, PAGE);
  for (const message of range(20)) void shell.send(message);
  assert.deepEqual(invoked, range(16).map((message) => ["utai", PAGE, message]));
});

test("a text for another page is not delivered", () => {
  const { ipc, post } = ipcOf(never);
  const delivered: string[] = [];
  pageShell(ipc, PAGE).receive((message) => delivered.push(message));
  post("6a1d0b7e-8c3f-4e25-b0d9-3f7a2c5e1b84", "for the page before");
  post(PAGE, "for this page");
  post("", "for no page");
  assert.deepEqual(delivered, ["for this page"]);
});

test("each clock record reaches every receiver that the page has added, as it came, also when one throws", async () => {
  const { ipc, send } = ipcOf(never);
  const shell = pageShell(ipc, PAGE);
  const delivered: [string, ArrayBuffer][] = [];
  shell.receive(() => assert.fail("a record is no text"));
  shell.clock((record) => delivered.push(["bridge", record]));
  shell.clock(() => {
    throw new Error("broken receiver");
  });
  shell.clock((record) => delivered.push(["test page", record]));
  const record = new ArrayBuffer(128);
  const surfaced = new Promise((resolve) => process.setUncaughtExceptionCaptureCallback(resolve));
  try {
    send("utai-clock", record);
    assert.deepEqual(delivered.map(([receiver]) => receiver), ["bridge", "test page"]);
    for (const [, given] of delivered) assert.equal(given, record);
    assert.match(String(await surfaced), /broken receiver/);
  } finally {
    process.setUncaughtExceptionCaptureCallback(null);
  }
});

test("a message that main does not take fails its call", async () => {
  const lost = new Error("the window is gone");
  const { ipc } = ipcOf(() => Promise.reject(lost));
  await assert.rejects(pageShell(ipc, PAGE).send("1"), lost);
});

test("the page's `withdrawn` reaches the brake", async () => {
  const { ipc, invoked } = ipcOf(async () => undefined);
  await assert.rejects(pageShell(ipc, PAGE).send("1", () => true), /withdrawn/);
  assert.deepEqual(invoked, []);
});
