// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import { test } from "node:test";
import { connectShell, readIdentity } from "../../src/bridge/connectShell.ts";
import { BATCH_HEADER } from "../../src/bridge/webView2Port.ts";

test("a window reads its id, kind and parameters from its address", () => {
  // As the shell writes it (shell/tauri/src/pages.rs): form encoding, with a plus sign for a space.
  const query = "?window=w2&kind=mixer&params=%7B%22name%22%3A%22a+%26+b%22%2C%22n%22%3A1%7D";
  assert.deepEqual(readIdentity(query), { windowId: "w2", kind: "mixer", params: { name: "a & b", n: 1 } });
  assert.deepEqual(readIdentity("?window=main"), { windowId: "main", kind: "", params: {} });
  assert.throws(() => readIdentity("?kind=mixer"), /no window id/);
  assert.throws(() => readIdentity("?window=w2&params=%5B1%5D"), /IPC_FRAME_MALFORMED/);
});

test("there is no shell in a plain browser", () => {
  assert.equal(connectShell(), null);
});

test("in a shell every call gives the one connection of the window, which sends to the shell and hears it", async () => {
  let deliver: (event: { data: unknown }) => void = () => assert.fail("nobody listens");
  let listeners = 0;
  const requests: { url: unknown; batch: string | null; body: { id: number; method: string } }[] = [];
  const faked = {
    chrome: {
      webview: {
        addEventListener: (_type: string, listener: typeof deliver) => {
          listeners++;
          deliver = listener;
        },
      },
    },
    location: { search: "?window=w2&kind=mixer&params=%7B%22n%22%3A1%7D" },
    fetch: async (url: unknown, init: RequestInit) => {
      const body = JSON.parse(String(init.body)) as { id: number; method: string };
      requests.push({ url, batch: new Headers(init.headers).get(BATCH_HEADER), body });
      return new Response(null, { status: 204 });
    },
  };
  const before = Object.fromEntries(Object.keys(faked).map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)]));
  for (const [name, value] of Object.entries(faked)) Object.defineProperty(globalThis, name, { value, configurable: true });
  try {
    const reports: string[] = [];
    const shell = connectShell(({ englishDetail }) => reports.push(englishDetail));
    assert.ok(shell !== null);
    assert.deepEqual([shell.bridge.windowId, shell.kind, shell.params], ["w2", "mixer", { n: 1 }]);
    assert.equal(connectShell(), shell);
    assert.equal(listeners, 1);

    // The bridge measures the clock at once by itself, one round trip after another; that first message makes the page
    // known to the shell, which passes core's notifications only to a page that has spoken.
    const tick = () => new Promise((resolve) => setImmediate(resolve));
    for (let sample = 0; sample < 8; sample++) {
      for (let turn = 0; requests.length <= sample; turn++) {
        assert.ok(turn < 100, `the bridge sent no request ${sample + 1}`);
        await tick();
      }
      const { url, batch, body } = requests[sample] as (typeof requests)[0];
      assert.deepEqual([url, batch, body.method], ["/.rpc", String(sample + 1), "shell.qpcSync"]);
      const result = { qpc: 1_000_000 + sample, qpcFrequency: 10_000_000 };
      deliver({ data: JSON.stringify({ jsonrpc: "2.0", id: body.id, result }) });
    }
    // toQpc throws until the mapping is measured.
    const synchronised = () => Number.isFinite((() => { try { return shell.bridge.qpc.toQpc(0); } catch { return Number.NaN; } })());
    for (let turn = 0; !synchronised(); turn++) {
      assert.ok(turn < 100, "the bridge's measurement did not end");
      await tick();
    }
    assert.equal(requests.length, 8);

    const opened = shell.bridge.windows.open({ kind: "meters", params: {} });
    for (let turn = 0; requests.length < 9; turn++) {
      assert.ok(turn < 100, "the bridge did not send shell.openWindow");
      await tick();
    }
    const { url, batch, body } = requests[8] as (typeof requests)[0];
    assert.deepEqual([url, batch, body.method], ["/.rpc", "9", "shell.openWindow"]);
    deliver({ data: JSON.stringify({ jsonrpc: "2.0", id: body.id, result: { windowId: "w3", ownerToken: "t" } }) });
    assert.deepEqual(await opened, { windowId: "w3", ownerToken: "t" });
    deliver({ data: "no JSON" });
    assert.deepEqual(reports, ["a message from the shell is not JSON"]);
  } finally {
    for (const [name, descriptor] of Object.entries(before)) {
      if (descriptor === undefined) Reflect.deleteProperty(globalThis, name);
      else Object.defineProperty(globalThis, name, descriptor);
    }
  }
});
